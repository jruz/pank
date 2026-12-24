use crate::config::{Script, embedded, evaluate};
use crate::provider::{self, Provider};
use std::{io, path, time::Duration};
use steel::steel_vm::register_fn::RegisterFn as _;
use steel::{rvals::SteelVal, steel_vm::engine::Engine};
use tokio::time;

const CODEX_LEVELS: &str = include_str!("../extensions/providers/codex.scm");

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Extension {
    Activityline,
    Adapter,
    Agent,
    Block,
    Builtins,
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
    Lifecycle,
    Messages,
    Models,
    Mouse,
    Preview,
    Statusline,
    Stop,
    Theme,
    ToolView,
    Tools,
}

pub struct Renderer {
    active: Engine,
    extension: Extension,
    failure: Option<String>,
    fallback: Option<Engine>,
    observed: Result<Vec<Script>, String>,
    path: path::PathBuf,
    pending: Option<tokio::task::JoinHandle<io::Result<Engine>>>,
    poll: time::Interval,
    snapshot: tokio::sync::watch::Receiver<SteelVal>,
}

pub struct Layout {
    pub blocks: Vec<crate::capabilities::blocks::Block>,
    pub spacing: crate::theme::Spacing,
}

pub enum BlockRenderer {
    Loading(tokio::task::JoinHandle<io::Result<Renderer>>),
    Ready(Box<Renderer>),
}

enum SelectionIssue {
    Configuration(String),
    Override(String),
}

pub struct Settings {
    context: Option<u32>,
    directory: path::PathBuf,
    error: Option<SelectionIssue>,
    initialized: bool,
    observed: Vec<Script>,
    path: path::PathBuf,
    pending: Option<tokio::task::JoinHandle<io::Result<Option<Selection>>>>,
    policy: Engine,
    preparation_revision: usize,
    preset: Provider,
    presets: Vec<Provider>,
    revision: usize,
    thinking: Option<provider::ThinkingLevel>,
}

struct Selection {
    active: Provider,
    context: Option<u32>,
    issue: Option<SelectionIssue>,
    prepared: Prepared,
    presets: Vec<Provider>,
    thinking: Option<provider::ThinkingLevel>,
}

pub struct Prepared {
    engine: Engine,
    sources: Vec<Script>,
}

pub fn roles(renderer: &Renderer) -> Result<crate::roles::Roles, crate::roles::Error> {
    let value = renderer
        .active
        .extract_value("subagents")
        .map_err(|error| {
            let reason = error.to_string();
            crate::roles::Error::Config(reason)
        })?;
    crate::roles::parse(&value)
}

fn read_profile(engine: &Engine) -> io::Result<crate::instructions::Profile> {
    let Ok(SteelVal::BoolV(load_agents_md)) = engine.extract_value("load-agents-md") else {
        let error = io::Error::other("config.scm: expected boolean load-agents-md");
        return Err(error);
    };
    let prompt = match engine.extract_value("system-prompt") {
        Ok(SteelVal::StringV(value)) if !value.trim().is_empty() => value.to_string(),
        _ => {
            let error = io::Error::other("config.scm: expected nonempty system-prompt");
            return Err(error);
        }
    };
    Ok(crate::instructions::Profile {
        load_agents_md,
        prompt,
    })
}

pub fn profile(config: &Renderer) -> io::Result<crate::instructions::Profile> {
    read_profile(&config.active)
}

pub fn initialization(
    config: &Renderer,
) -> futures_util::future::BoxFuture<'static, io::Result<Option<Prepared>>> {
    let path = config.path.clone();
    let snapshot = config.snapshot.clone();
    let extension = config.extension;
    Box::pin(async move {
        let code = crate::config::source(&path).await?;
        if code.is_empty() {
            return Ok(None);
        }
        tokio::task::spawn_blocking(move || {
            let mut active = compile(&code, &snapshot, extension)?;
            render(Extension::Config, &mut active, &[])?;
            let prepared = Prepared {
                engine: active,
                sources: code,
            };
            let ready = Some(prepared);
            Ok(ready)
        })
        .await
        .map_err(io::Error::other)?
    })
}

pub fn initialized(config: &mut Renderer, prepared: Option<Prepared>) {
    if let Some(prepared) = prepared {
        config.active = prepared.engine;
        config.observed = Ok(prepared.sources);
    }
}

pub async fn initialize(config: &mut Renderer) -> io::Result<()> {
    let prepared = initialization(config).await?;
    initialized(config, prepared);
    Ok(())
}

#[must_use]
pub fn failure(renderer: &Renderer) -> Option<&str> {
    renderer.failure.as_deref()
}
#[must_use]
pub fn active(settings: &Settings) -> Provider {
    let mut provider = settings.preset.clone();
    if let Some(level) = &settings.thinking {
        provider.effort = level.clone();
    }
    provider
}

#[must_use]
pub fn model_context(settings: &Settings) -> Option<u32> {
    settings.context
}

fn context_window(policy: &mut Engine, provider: &Provider) -> io::Result<Option<u32>> {
    let args = [provider::identifier(provider), provider.model.as_str()]
        .into_iter()
        .map(|text| {
            let value = text.to_owned().into();
            SteelVal::StringV(value)
        })
        .collect();
    let result = policy
        .call_function_by_name_with_args("model-context", args)
        .map_err(io::Error::other)?;
    if result == SteelVal::BoolV(false) {
        return Ok(None);
    }
    let SteelVal::StringV(value) = result else {
        let error = io::Error::other("model-context must return a token count or #f");
        return Err(error);
    };
    let count = value.parse::<std::num::NonZeroU32>().map_err(|error| {
        let reason = format!("invalid model context window {value}: {error}");
        io::Error::other(reason)
    })?;
    let size = count.get();
    let context = Some(size);
    Ok(context)
}

#[must_use]
pub fn error(settings: &Settings) -> Option<&str> {
    match settings.error.as_ref()? {
        SelectionIssue::Configuration(reason) | SelectionIssue::Override(reason) => Some(reason),
    }
}

fn compile(
    sources: &[Script],
    snapshot: &tokio::sync::watch::Receiver<SteelVal>,
    extension: Extension,
) -> io::Result<Engine> {
    let mut engine = Engine::new();
    crate::capabilities::render::register(&mut engine);
    let facts = snapshot.clone();
    engine.register_fn("ui-measurements", move || facts.borrow().clone());
    let api = include_str!("capabilities/ui.scm");
    let entries = Vec::<SteelVal>::new().into_iter().collect();
    let empty = SteelVal::ListV(entries);
    engine.register_value("subagents", empty);
    let api = embedded(api);
    evaluate(&mut engine, api)?;
    let measurements = embedded(include_str!("../extensions/measurements.scm"));
    evaluate(&mut engine, measurements)?;
    if matches!(extension, Extension::Config) {
        let declarations = embedded(CODEX_LEVELS);
        evaluate(&mut engine, declarations)?;
        let models = source(Extension::Models);
        let policy = embedded(models);
        evaluate(&mut engine, policy)?;
        let code = source(Extension::Config);
        let bundled = embedded(code);
        evaluate(&mut engine, bundled)?;
    }
    for script in sources {
        let source = script.clone();
        evaluate(&mut engine, source)?;
    }
    Ok(engine)
}

pub fn explicit(path: &path::Path) -> io::Result<&'static str> {
    use clap::ValueEnum as _;
    let invalid = || {
        let message = format!(
            "Expected a named Scheme extension such as theme.scm: {}",
            path.display()
        );
        io::Error::other(message)
    };
    let name = path
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
        .ok_or_else(invalid)?;
    Extension::value_variants()
        .iter()
        .filter(|item| !matches!(item, Extension::Config))
        .map(|item| file(*item))
        .filter(|candidate| {
            name == *candidate
                || name
                    .strip_suffix(candidate)
                    .is_some_and(|prefix| prefix.ends_with('-'))
        })
        .max_by_key(|candidate| candidate.len())
        .ok_or_else(invalid)
}

#[must_use]
pub fn file(extension: Extension) -> &'static str {
    match extension {
        Extension::Activityline => "activityline.scm",
        Extension::Block => "block.scm",
        Extension::Messages => "messages.scm",
        Extension::Keybindings => "keybindings.scm",
        Extension::Builtins => "builtins.scm",
        Extension::Adapter => "adapter.scm",
        Extension::Agent => "agent.scm",
        Extension::Commands => "commands.scm",
        Extension::Config => "config.scm",
        Extension::Facts => "facts.scm",
        Extension::Handoff => "handoff.scm",
        Extension::Instructions => "instructions.scm",
        Extension::Interface => "interface.scm",
        Extension::Layout => "layout.scm",
        Extension::Lifecycle => "lifecycle.scm",
        Extension::Models => "models.scm",
        Extension::Mouse => "mouse.scm",
        Extension::Preview => "preview.scm",
        Extension::Input => "input.scm",
        Extension::Conversation => "conversation.scm",
        Extension::Statusline => "statusline.scm",
        Extension::Stop => "stop.scm",
        Extension::Theme => "theme.scm",
        Extension::ToolView => "tool-view.scm",
        Extension::Tools => "tools.scm",
    }
}

fn spinner(engine: &Engine) -> io::Result<String> {
    read_profile(engine)?;
    let Ok(SteelVal::BoolV(enabled)) = engine.extract_value("spinner") else {
        let error = io::Error::other("config.scm: expected boolean spinner");
        return Err(error);
    };
    let state = enabled.to_string();
    Ok(state)
}

fn render(extension: Extension, engine: &mut Engine, args: &[&str]) -> io::Result<String> {
    let (function, args) = match extension {
        Extension::Config => return spinner(engine),
        Extension::Adapter
        | Extension::Agent
        | Extension::Commands
        | Extension::Facts
        | Extension::Handoff
        | Extension::Instructions
        | Extension::Lifecycle
        | Extension::Models
        | Extension::Preview
        | Extension::Stop
        | Extension::Tools => {
            let reason = format!("{} does not render", file(extension));
            let error = io::Error::other(reason);
            return Err(error);
        }
        Extension::Activityline => ("render-activityline", args),
        Extension::Messages => ("render-messages", args),
        Extension::Block => ("render-block", &[][..]),
        Extension::Mouse => ("on-mouse", args),
        Extension::Keybindings => ("on-input", args),
        Extension::Builtins => ("route-command", args),
        Extension::Interface => ("interface", args),
        Extension::Layout => ("layout", args),
        Extension::Input => ("render-prompt", args),
        Extension::Conversation => ("render-response", args),
        Extension::ToolView => ("tool-view", args),
        Extension::Theme => ("theme", args),
        Extension::Statusline => ("render-statusline", &[][..]),
    };
    let values = args
        .iter()
        .map(|arg| {
            let text = (*arg).to_owned();
            let value = text.into();
            SteelVal::StringV(value)
        })
        .collect();
    let result = engine
        .call_function_by_name_with_args(function, values)
        .map_err(io::Error::other)?;
    let SteelVal::StringV(text) = result else {
        let reason = format!("{function}: expected text");
        let error = io::Error::other(reason);
        return Err(error);
    };
    let output = text.to_string();
    validate(extension, args, &output)?;
    Ok(output)
}

fn validate(extension: Extension, args: &[&str], input: &str) -> io::Result<()> {
    match extension {
        Extension::Layout => {
            crate::theme::spacing(input).map_err(io::Error::other)?;
        }
        Extension::Conversation => {
            crate::theme::layout(input).map_err(io::Error::other)?;
        }
        Extension::Theme => {
            crate::theme::parse(input).map_err(io::Error::other)?;
        }
        Extension::Mouse => {
            crate::selection::action(input).map_err(io::Error::other)?;
        }
        Extension::Keybindings => {
            crate::editor::binding(input).map_err(io::Error::other)?;
        }
        Extension::Activityline
        | Extension::Messages
        | Extension::Block
        | Extension::Statusline => {}
        Extension::Interface if args == ["loading"] => {}
        Extension::Interface
            if args == ["selection-style"] || args == ["message-pending-style"] =>
        {
            crate::selection::style(input).map_err(io::Error::other)?;
        }
        _ if input.is_empty() => {
            let reason = format!("{}: expected nonempty text", file(extension));
            let error = io::Error::other(reason);
            return Err(error);
        }
        Extension::Adapter
        | Extension::Agent
        | Extension::Builtins
        | Extension::Commands
        | Extension::Config
        | Extension::Facts
        | Extension::Handoff
        | Extension::Instructions
        | Extension::Interface
        | Extension::Models
        | Extension::Lifecycle
        | Extension::Preview
        | Extension::Input
        | Extension::Stop
        | Extension::ToolView
        | Extension::Tools => {}
    }
    Ok(())
}

#[must_use]
pub fn source(extension: Extension) -> &'static str {
    match extension {
        Extension::Activityline => include_str!("../extensions/activityline.scm"),
        Extension::Messages => include_str!("../extensions/messages.scm"),
        Extension::Block => "(define (render-block) \"\")",
        Extension::Keybindings => include_str!("../extensions/keybindings.scm"),
        Extension::Builtins => include_str!("../extensions/builtins.scm"),
        Extension::Adapter => crate::runtime::ADAPTER,
        Extension::Agent => crate::runtime::AGENT,
        Extension::Commands => include_str!("../extensions/commands.scm"),
        Extension::Config => include_str!("../extensions/config.scm"),
        Extension::Facts => include_str!("../extensions/facts.scm"),
        Extension::Handoff => include_str!("../extensions/handoff.scm"),
        Extension::Instructions => crate::instructions::BUNDLED,
        Extension::Interface => include_str!("../extensions/interface.scm"),
        Extension::Layout => include_str!("../extensions/layout.scm"),
        Extension::Lifecycle => include_str!("../extensions/lifecycle.scm"),
        Extension::Models => include_str!("../extensions/models.scm"),
        Extension::Mouse => include_str!("../extensions/mouse.scm"),
        Extension::Preview => crate::hooks::PREVIEW,
        Extension::Input => include_str!("../extensions/input.scm"),
        Extension::Conversation => include_str!("../extensions/conversation.scm"),
        Extension::Statusline => include_str!("../extensions/statusline.scm"),
        Extension::Stop => crate::hooks::STOP,
        Extension::Theme => include_str!("../extensions/theme.scm"),
        Extension::ToolView => include_str!("../extensions/tool-view.scm"),
        Extension::Tools => crate::hooks::TOOLS,
    }
}

pub async fn changed(renderer: &mut Renderer, args: &[&str]) {
    loop {
        if let Some(task) = &mut renderer.pending {
            let outcome = match task.await {
                Ok(result) => result,
                Err(error) => {
                    let failure = io::Error::other(error);
                    Err(failure)
                }
            };
            renderer.pending = None;
            match outcome {
                Ok(candidate) => {
                    let previous = std::mem::replace(&mut renderer.active, candidate);
                    renderer.fallback = Some(previous);
                    renderer.failure = None;
                }
                Err(error) => {
                    tracing::warn!(%error);
                    let reason = error.to_string();
                    renderer.failure = Some(reason);
                }
            }
            return;
        }
        renderer.poll.tick().await;
        let observed = match crate::config::source(&renderer.path).await {
            Ok(scripts) if scripts.is_empty() && matches!(renderer.extension, Extension::Block) => {
                let file = renderer.path.display();
                let reason = format!("Missing renderer: {file}");
                Err(reason)
            }
            Ok(mut scripts) => {
                if scripts.is_empty() {
                    let bundled = source(renderer.extension);
                    let embedded = embedded(bundled);
                    scripts.push(embedded);
                }
                if matches!(renderer.extension, Extension::Builtins)
                    && matches!(scripts.first(), Some(Script::Local(..)))
                {
                    let base = source(renderer.extension);
                    let bundled = embedded(base);
                    scripts.insert(0, bundled);
                }
                Ok(scripts)
            }
            Err(error) => {
                let reason = source_failure(&renderer.path, &error);
                Err(reason)
            }
        };
        if observed == renderer.observed {
            continue;
        }
        renderer.observed = observed;
        let code = match &renderer.observed {
            Ok(code) => code,
            Err(reason) => {
                let failure = reason.clone();
                renderer.failure = Some(failure);
                return;
            }
        };
        let scripts = code.clone();
        let snapshot = renderer.snapshot.clone();
        let extension = renderer.extension;
        let arguments = args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>();
        let task = tokio::task::spawn_blocking(move || {
            let mut candidate = compile(&scripts, &snapshot, extension)?;
            let values = arguments.iter().map(String::as_str).collect::<Vec<_>>();
            if matches!(extension, Extension::Layout) {
                layout_value(&mut candidate)?;
                return Ok(candidate);
            }
            if matches!(extension, Extension::Block) {
                block_value(&mut candidate)?;
                return Ok(candidate);
            }
            render(extension, &mut candidate, &values)?;
            Ok(candidate)
        });
        renderer.pending = Some(task);
    }
}

pub fn renderer(directory: &path::Path, extension: Extension) -> io::Result<Renderer> {
    let empty = SteelVal::BoolV(false);
    let (_, snapshot) = tokio::sync::watch::channel(empty);
    connected(directory, extension, snapshot)
}

pub fn connected(
    directory: &path::Path,
    extension: Extension,
    snapshot: tokio::sync::watch::Receiver<SteelVal>,
) -> io::Result<Renderer> {
    let text = vec![embedded(source(extension))];
    connected_sources(directory, extension, snapshot, text)
}

fn source_failure(file: &path::Path, error: &io::Error) -> String {
    format!("{}: {error}", file.display())
}

pub fn replacement(
    directory: &path::Path,
    extension: Extension,
    snapshot: tokio::sync::watch::Receiver<SteelVal>,
    sources: io::Result<Vec<Script>>,
) -> io::Result<Renderer> {
    let (reason, observed) = match sources {
        Ok(scripts) if scripts.is_empty() => return connected(directory, extension, snapshot),
        Ok(scripts) => {
            let reader = snapshot.clone();
            let candidate = scripts.clone();
            match connected_sources(directory, extension, reader, candidate) {
                Ok(renderer) => return Ok(renderer),
                Err(error) => (error.to_string(), Ok(scripts)),
            }
        }
        Err(error) => {
            let name = file(extension);
            let path = directory.join(name);
            let reason = source_failure(&path, &error);
            (reason.clone(), Err(reason))
        }
    };
    tracing::warn!(%reason);
    let bundled = connected(directory, extension, snapshot)?;
    Ok(Renderer {
        failure: Some(reason),
        observed,
        ..bundled
    })
}

fn connected_sources(
    directory: &path::Path,
    extension: Extension,
    snapshot: tokio::sync::watch::Receiver<SteelVal>,
    text: Vec<Script>,
) -> io::Result<Renderer> {
    let delay = Duration::from_millis(250);
    let mut poll = time::interval(delay);
    poll.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
    let active = compile(&text, &snapshot, extension)?;
    let name = file(extension);
    let root = if matches!(extension, Extension::Config) {
        crate::config::directory().map_err(io::Error::other)?
    } else {
        directory.to_owned()
    };
    Ok(Renderer {
        active,
        extension,
        failure: None,
        fallback: None,
        observed: Ok(text),
        path: root.join(name),
        pending: None,
        poll,
        snapshot,
    })
}

pub fn markdown(
    renderer: &mut Renderer,
    source: &str,
    colors: &crate::theme::Palette,
    width: usize,
) -> std::io::Result<Vec<ratatui::text::Line<'static>>> {
    let content = source.to_owned();
    let value = content.into();
    let args = vec![SteelVal::StringV(value)];
    let result = renderer
        .active
        .call_function_by_name_with_args("render-markdown", args)
        .map_err(|error| {
            let reason = error.to_string();
            io::Error::other(reason)
        })?;
    crate::capabilities::render::draw(&result, colors, width).map_err(io::Error::other)
}

pub fn tool_card(
    renderer: &mut Renderer,
    event: &serde_json::Value,
    colors: &crate::theme::Palette,
    width: usize,
) -> Result<Vec<ratatui::text::Line<'static>>, io::Error> {
    let value = crate::capabilities::render::data(event);
    let result = renderer
        .active
        .call_function_by_name_with_args("tool-card", vec![value])
        .map_err(|error| {
            let reason = error.to_string();
            io::Error::other(reason)
        })?;
    crate::capabilities::render::draw(&result, colors, width).map_err(io::Error::other)
}

fn blocks_value(engine: &mut Engine) -> io::Result<Vec<crate::capabilities::blocks::Block>> {
    let args = Vec::new();
    let value = engine
        .call_function_by_name_with_args("layout-blocks", args)
        .map_err(io::Error::other)?;
    crate::capabilities::blocks::parse(&value).map_err(io::Error::other)
}

fn string_value(engine: &mut Engine, function: &str) -> io::Result<String> {
    let args = Vec::new();
    let value = engine
        .call_function_by_name_with_args(function, args)
        .map_err(io::Error::other)?;
    let SteelVal::StringV(source) = value else {
        let reason = format!("{function}: expected text");
        let error = io::Error::other(reason);
        return Err(error);
    };
    let text = source.to_string();
    Ok(text)
}

fn block_value(engine: &mut Engine) -> io::Result<String> {
    string_value(engine, "render-block")
}

fn layout_value(engine: &mut Engine) -> io::Result<Layout> {
    let source = string_value(engine, "layout")?;
    let spacing = crate::theme::spacing(&source).map_err(io::Error::other)?;
    let blocks = blocks_value(engine)?;
    Ok(Layout { blocks, spacing })
}

pub fn layout(renderer: &mut Renderer) -> io::Result<Layout> {
    recover(renderer, layout_value)
}

pub fn custom(layout: &Renderer, name: &str) -> io::Result<BlockRenderer> {
    let root = layout
        .path
        .parent()
        .ok_or_else(|| io::Error::other("Missing extension directory"))?
        .to_owned();
    let file = format!("{name}.scm");
    let path = root.join(file);
    let snapshot = layout.snapshot.clone();
    let pending = tokio::task::spawn_blocking(move || {
        let mut renderer = connected(&root, Extension::Block, snapshot)?;
        renderer.path = path;
        Ok(renderer)
    });
    let loading = BlockRenderer::Loading(pending);
    Ok(loading)
}

pub fn block_text(renderer: &mut BlockRenderer) -> String {
    match renderer {
        BlockRenderer::Loading(_) => String::new(),
        BlockRenderer::Ready(renderer) => text(renderer, &[]),
    }
}

#[must_use]
pub fn block_error(renderer: &BlockRenderer) -> Option<&str> {
    match renderer {
        BlockRenderer::Loading(_) => None,
        BlockRenderer::Ready(renderer) => failure(renderer),
    }
}

async fn changed_block(renderer: &mut BlockRenderer) -> io::Result<()> {
    match renderer {
        BlockRenderer::Loading(task) => {
            let loaded = task.await.map_err(io::Error::other)??;
            let ready = Box::new(loaded);
            *renderer = BlockRenderer::Ready(ready);
        }
        BlockRenderer::Ready(renderer) => changed(renderer, &[]).await,
    }
    Ok(())
}

pub async fn changed_blocks(renderers: &mut [(String, BlockRenderer)]) -> io::Result<()> {
    use futures_util::StreamExt as _;
    let changes = renderers.iter_mut().map(|(_, renderer)| {
        let change = changed_block(renderer);
        Box::pin(change)
    });
    let mut pending = futures_util::stream::FuturesUnordered::from_iter(changes);
    match pending.next().await {
        Some(outcome) => outcome,
        None => std::future::pending().await,
    }
}

fn recover<Output, Evaluate>(renderer: &mut Renderer, evaluate: Evaluate) -> io::Result<Output>
where
    Evaluate: Fn(&mut Engine) -> io::Result<Output>,
{
    match evaluate(&mut renderer.active) {
        Ok(value) => return Ok(value),
        Err(error) => {
            tracing::warn!(%error);
            let reason = error.to_string();
            renderer.failure = Some(reason);
        }
    }
    if let Some(mut previous) = renderer.fallback.take() {
        match evaluate(&mut previous) {
            Ok(value) => {
                renderer.active = previous;
                return Ok(value);
            }
            Err(error) => tracing::warn!(%error),
        }
    }
    let code = source(renderer.extension);
    let bundled = [embedded(code)];
    let mut embedded = compile(&bundled, &renderer.snapshot, renderer.extension)?;
    let value = evaluate(&mut embedded)?;
    renderer.active = embedded;
    Ok(value)
}

pub fn text(renderer: &mut Renderer, args: &[&str]) -> String {
    let extension = renderer.extension;
    let evaluate = |engine: &mut Engine| render(extension, engine, args);
    let outcome = if matches!(extension, Extension::Block) {
        recover(renderer, block_value)
    } else {
        recover(renderer, evaluate)
    };
    match outcome {
        Ok(value) => value,
        Err(error) => error.to_string(),
    }
}

fn provider_value(provider: &Provider) -> SteelVal {
    let fields = [
        provider::identifier(provider).to_owned(),
        provider.model.clone(),
        provider::thinking_text(&provider.effort).to_owned(),
    ];
    let values = fields
        .into_iter()
        .map(|text| {
            let value = text.into();
            SteelVal::StringV(value)
        })
        .collect();
    SteelVal::ListV(values)
}

fn preset_values(presets: &[Provider]) -> SteelVal {
    let values = presets.iter().map(provider_value).collect();
    SteelVal::ListV(values)
}

fn selection_value(presets: &[Provider], value: &SteelVal) -> io::Result<Provider> {
    presets
        .iter()
        .find(|preset| provider_value(preset) == *value)
        .cloned()
        .ok_or_else(|| io::Error::other("models.scm: selection must be a configured preset"))
}

fn validate_level(
    policy: &mut Engine,
    provider: &Provider,
    level: &provider::ThinkingLevel,
) -> io::Result<()> {
    let args = vec![
        SteelVal::StringV(provider::identifier(provider).into()),
        SteelVal::StringV(provider.model.clone().into()),
        SteelVal::StringV(provider::thinking_text(level).into()),
    ];
    policy
        .call_function_by_name_with_args("validate-thinking", args)
        .map_err(io::Error::other)?;
    Ok(())
}

fn selected(
    policy: &mut Engine,
    presets: &[Provider],
    current: Option<&Provider>,
) -> io::Result<Provider> {
    let value = match current {
        Some(current) => provider_value(current),
        None => SteelVal::BoolV(false),
    };
    let args = vec![preset_values(presets), value, SteelVal::BoolV(false)];
    let result = policy
        .call_function_by_name_with_args("select-model", args)
        .map_err(|error| {
            let reason = format!("config.scm: select-model failed: {error}");
            io::Error::other(reason)
        })?;
    selection_value(presets, &result)
}

fn model_policy(sources: &[Script]) -> io::Result<(Engine, Vec<Provider>)> {
    let mut engine = Engine::new();
    for script in sources {
        let code = script.clone();
        evaluate(&mut engine, code)?;
    }
    let Ok(SteelVal::ListV(models)) = engine.extract_value("models") else {
        let error = io::Error::other(
            "config.scm: models must be a nonempty list of provider/model:level strings",
        );
        return Err(error);
    };
    if models.is_empty() {
        let error = io::Error::other("config.scm: models must not be empty");
        return Err(error);
    }
    let mut presets = Vec::new();
    for value in models.iter() {
        let SteelVal::StringV(preset) = value else {
            let error = io::Error::other("config.scm: models must contain preset strings");
            return Err(error);
        };
        let provider = provider::preset(preset).map_err(io::Error::other)?;
        validate_level(&mut engine, &provider, &provider.effort)?;
        presets.push(provider);
    }
    let subagents = engine
        .extract_value("subagents")
        .map_err(io::Error::other)?;
    let subagent_presets = engine
        .call_function_by_name_with_args("subagent-models", vec![subagents])
        .map_err(io::Error::other)?;
    let SteelVal::ListV(workers) = subagent_presets else {
        let error = io::Error::other("models.scm: subagent-models must return preset strings");
        return Err(error);
    };
    for value in workers.iter() {
        let SteelVal::StringV(preset) = value else {
            let error = io::Error::other("config.scm: subagent model must be a preset string");
            return Err(error);
        };
        let provider = provider::preset(preset).map_err(io::Error::other)?;
        validate_level(&mut engine, &provider, &provider.effort)?;
    }
    Ok((engine, presets))
}

pub fn select(settings: &mut Settings, action: &str) -> io::Result<bool> {
    if let Some(SelectionIssue::Configuration(reason)) = &settings.error {
        let reason = reason.clone();
        let error = io::Error::other(reason);
        return Err(error);
    }
    let override_value = match &settings.thinking {
        Some(level) => {
            let text = provider::thinking_text(level).into();
            SteelVal::StringV(text)
        }
        None => SteelVal::BoolV(false),
    };
    let args = vec![
        SteelVal::StringV(action.into()),
        preset_values(&settings.presets),
        provider_value(&settings.preset),
        override_value,
    ];
    let value = settings
        .policy
        .call_function_by_name_with_args("apply-model-action", args)
        .map_err(io::Error::other)?;
    let SteelVal::ListV(values) = value else {
        let error = io::Error::other("models.scm: expected (configured-preset thinking-override)");
        return Err(error);
    };
    let mut fields = values.iter();
    let (Some(configured), Some(thinking), None) = (fields.next(), fields.next(), fields.next())
    else {
        let error = io::Error::other("models.scm: expected (configured-preset thinking-override)");
        return Err(error);
    };
    let configured = selection_value(&settings.presets, configured)?;
    let thinking = if thinking == &SteelVal::BoolV(false) {
        None
    } else {
        let SteelVal::StringV(level) = thinking else {
            let error = io::Error::other("models.scm: expected a thinking level or #f");
            return Err(error);
        };
        let level = provider::thinking(level).map_err(io::Error::other)?;
        validate_level(&mut settings.policy, &configured, &level)?;
        Some(level)
    };
    let context = context_window(&mut settings.policy, &configured)?;
    let before = active(settings);
    settings.context = context;
    settings.preset = configured;
    settings.thinking = thinking;
    settings.error = None;
    settings.revision += 1;
    Ok(before != active(settings))
}

pub fn settings() -> io::Result<Settings> {
    let root = crate::config::directory().map_err(io::Error::other)?;
    settings_in(&root)
}

pub fn settings_in(directory: &path::Path) -> io::Result<Settings> {
    let declarations = embedded(CODEX_LEVELS);
    let models = source(Extension::Models);
    let models = embedded(models);
    let bundled = source(Extension::Config);
    let bundled = embedded(bundled);
    let sources = vec![declarations, models, bundled];
    let (mut policy, presets) = model_policy(&sources)?;
    let preset = selected(&mut policy, &presets, None)?;
    let context = context_window(&mut policy, &preset)?;
    let root = crate::config::directory().map_err(io::Error::other)?;
    Ok(Settings {
        context,
        directory: directory.to_owned(),
        preset,
        thinking: None,
        presets,
        initialized: false,
        policy,
        error: None,
        observed: sources,
        path: root.join("config.scm"),
        preparation_revision: 0,
        pending: None,
        revision: 0,
    })
}

#[must_use]
pub fn loading(settings: &Settings) -> bool {
    settings.pending.is_some()
}

pub fn start_refresh(settings: &mut Settings) {
    if settings.pending.is_some() {
        return;
    }
    let path = settings.path.clone();
    let directory = settings.directory.clone();
    let observed = settings.observed.clone();
    let current = settings.initialized.then(|| settings.preset.clone());
    let thinking = settings.thinking.clone();
    let task = tokio::spawn(async move {
        let root = &directory;
        let mut candidate = vec![embedded(CODEX_LEVELS)];
        let provider_file = root.join("providers/codex.scm");
        let declarations = crate::config::source(&provider_file).await?;
        let providers = crate::config::overrides(declarations, CODEX_LEVELS);
        candidate.extend(providers);
        let models = source(Extension::Models);
        let bundled_models = embedded(models);
        candidate.push(bundled_models);
        let file = root.join("models.scm");
        let policy = crate::config::source(&file).await?;
        let overrides = crate::config::overrides(policy, models);
        candidate.extend(overrides);
        let bundled = source(Extension::Config);
        let config = embedded(bundled);
        candidate.push(config);
        let scripts = crate::config::source(&path).await?;
        let configured = crate::config::overrides(scripts, bundled);
        candidate.extend(configured);
        if candidate == observed {
            return Ok(None);
        }
        tokio::task::spawn_blocking(move || {
            let (mut engine, presets) = model_policy(&candidate)?;
            let previous = current.as_ref();
            let active = selected(&mut engine, &presets, previous)?;
            let context = context_window(&mut engine, &active)?;
            let thinking = if current.as_ref() == Some(&active) {
                thinking
            } else {
                None
            };
            let issue = match &thinking {
                Some(level) => match validate_level(&mut engine, &active, level) {
                    Ok(()) => None,
                    Err(error) => {
                        let reason = format!("{error} — select another level or preset");
                        let issue = SelectionIssue::Override(reason);
                        Some(issue)
                    }
                },
                None => None,
            };
            let prepared = Prepared {
                engine,
                sources: candidate,
            };
            let selection = Selection {
                active,
                context,
                issue,
                prepared,
                presets,
                thinking,
            };
            let ready = Some(selection);
            Ok(ready)
        })
        .await
        .map_err(io::Error::other)?
    });
    settings.preparation_revision = settings.revision;
    settings.pending = Some(task);
}

pub async fn refresh(settings: &mut Settings) -> bool {
    start_refresh(settings);
    let outcome = match &mut settings.pending {
        Some(task) => match task.await {
            Ok(result) => result,
            Err(error) => {
                let error = io::Error::other(error);
                Err(error)
            }
        },
        None => return false,
    };
    settings.pending = None;
    if settings.preparation_revision != settings.revision {
        start_refresh(settings);
        return false;
    }
    match outcome {
        Ok(Some(selection)) => {
            let before = active(settings);
            settings.observed = selection.prepared.sources;
            settings.context = selection.context;
            settings.error = selection.issue;
            settings.initialized = true;
            settings.policy = selection.prepared.engine;
            settings.preset = selection.active;
            settings.thinking = selection.thinking;
            settings.presets = selection.presets;
            before != active(settings)
        }
        Ok(None) => {
            settings.initialized = true;
            false
        }
        Err(error) => {
            settings.observed.clear();
            let reason = error.to_string();
            let issue = SelectionIssue::Configuration(reason);
            settings.error = Some(issue);
            false
        }
    }
}
