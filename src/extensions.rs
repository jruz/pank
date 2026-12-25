use crate::config::{self, Script, evaluate};
use crate::diagnostics;
use crate::modules::{self, Extension};
use crate::provider::{self, Provider};
use crate::watch::{self, Changes};
use crate::watchdog;
use std::{io, path};
use steel::{rvals::SteelVal, steel_vm::engine::Engine};

pub struct Renderer {
    active: Engine,
    changes: Changes,
    directory: path::PathBuf,
    extension: Extension,
    failure: Option<String>,
    fallback: Option<Engine>,
    generation: usize,
    observed: Result<Vec<Script>, String>,
    path: path::PathBuf,
    pending: Option<tokio::task::JoinHandle<io::Result<Prepared>>>,
    revision: Option<u64>,
    working: Vec<Script>,
}

#[derive(PartialEq, Eq)]
pub struct Inputs {
    facts: Option<SteelVal>,
    generation: usize,
    state: Option<String>,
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

#[derive(Clone)]
pub struct Details {
    pub context: Option<u32>,
    pub label: String,
}

pub struct Settings {
    details: Details,
    directory: path::PathBuf,
    error: Option<SelectionIssue>,
    initialized: bool,
    observed: Vec<Script>,
    pending: Option<tokio::task::JoinHandle<io::Result<Option<Selection>>>>,
    policy: Engine,
    preparation_revision: usize,
    preset: Provider,
    presets: Vec<Provider>,
    revision: usize,
    thinking: Option<provider::ThinkingLevel>,
    working: Vec<Script>,
}

struct Selection {
    active: Provider,
    details: Details,
    issue: Option<SelectionIssue>,
    prepared: Prepared,
    presets: Vec<Provider>,
    thinking: Option<provider::ThinkingLevel>,
}

pub struct Prepared {
    engine: Engine,
    sources: Vec<Script>,
}

pub fn roles(renderer: &mut Renderer) -> Result<crate::roles::Roles, crate::roles::Error> {
    let engine = &mut renderer.active;
    let value = engine.extract_value("subagents").map_err(|error| {
        let reason = error.to_string();
        crate::roles::Error::Config(reason)
    })?;
    crate::roles::parse(&value, |provider| {
        context_window(engine, provider).map_err(|error| {
            let reason = error.to_string();
            crate::roles::Error::Config(reason)
        })
    })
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
        agents_md: load_agents_md.then_some(crate::instructions::Scope::All),
        prompt,
    })
}

pub fn profile(config: &Renderer) -> io::Result<crate::instructions::Profile> {
    read_profile(&config.active)
}

pub fn initialization(
    config: &Renderer,
) -> futures_util::future::BoxFuture<'static, io::Result<Option<Prepared>>> {
    let directory = config.directory.clone();
    let extension = config.extension;
    Box::pin(async move {
        let code = modules::scripts(extension, &directory).await?;
        if !modules::customized(&code) {
            return Ok(None);
        }
        tokio::task::spawn_blocking(move || {
            let mut active = compile(&code)?;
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
        config.generation += 1;
        config.working.clone_from(&prepared.sources);
        config.observed = Ok(prepared.sources);
    }
}

pub async fn initialize(config: &mut Renderer) -> io::Result<()> {
    let prepared = initialization(config).await?;
    initialized(config, prepared);
    Ok(())
}

#[must_use]
pub fn inputs(renderer: &Renderer) -> Inputs {
    let bundled = renderer
        .observed
        .as_ref()
        .is_ok_and(|scripts| !modules::customized(scripts));
    let (facts, state) = if bundled {
        (None, None)
    } else {
        let current = crate::capabilities::api::facts();
        (Some(current), config::state(&renderer.path))
    };
    Inputs {
        facts,
        generation: renderer.generation,
        state,
    }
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
pub fn model_details(settings: &Settings) -> &Details {
    &settings.details
}

fn context_window(policy: &mut Engine, provider: &Provider) -> io::Result<Option<u32>> {
    let args = [provider.name.as_str(), provider.model.as_str()]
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

fn details(policy: &mut Engine, provider: &Provider) -> io::Result<Details> {
    let text = provider.name.clone().into();
    let name = SteelVal::StringV(text);
    let value = policy
        .call_function_by_name_with_args("provider-label", vec![name])
        .map_err(io::Error::other)?;
    let SteelVal::StringV(label) = value else {
        let reason = format!("provider {}: label must be text", provider.name);
        let error = io::Error::other(reason);
        return Err(error);
    };
    Ok(Details {
        context: context_window(policy, provider)?,
        label: label.to_string(),
    })
}

#[must_use]
pub fn error(settings: &Settings) -> Option<&str> {
    match settings.error.as_ref()? {
        SelectionIssue::Configuration(reason) | SelectionIssue::Override(reason) => Some(reason),
    }
}

fn load(engine: &mut Engine, scripts: &[Script]) -> io::Result<()> {
    crate::capabilities::api::prepare(engine)?;
    for script in scripts {
        let source = script.clone();
        evaluate(engine, source)?;
    }
    Ok(())
}

fn compile(scripts: &[Script]) -> io::Result<Engine> {
    let mut engine = Engine::new();
    load(&mut engine, scripts)?;
    Ok(engine)
}

fn strings(values: &[&str]) -> Vec<SteelVal> {
    values
        .iter()
        .map(|item| {
            let text = (*item).to_owned();
            let value = text.into();
            SteelVal::StringV(value)
        })
        .collect()
}

fn probe_view(engine: &mut Engine, function: &str, args: Vec<SteelVal>) -> io::Result<()> {
    let colors = crate::theme::Palette::default();
    drawn(engine, function, args, &colors, 80).map(drop)
}

fn probe(extension: Extension, engine: &mut Engine, args: &[&str]) -> io::Result<()> {
    if matches!(extension, Extension::Layout) {
        return layout_value(engine).map(drop);
    }
    if matches!(extension, Extension::Block) {
        return block_value(engine).map(drop);
    }
    if matches!(extension, Extension::Activityline) {
        return probe_view(engine, "render-activityline", vec![SteelVal::BoolV(false)]);
    }
    if matches!(extension, Extension::Input) {
        let working = strings(&["streaming", "0"]);
        probe_view(engine, "render-working", working)?;
        let label = strings(&["1", "80"]);
        probe_view(engine, "render-scroll-label", label)?;
    }
    render(extension, engine, args).map(drop)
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
        Extension::Accounts
        | Extension::Activityline
        | Extension::Adapter
        | Extension::Agent
        | Extension::ClaudeAgent
        | Extension::Codex
        | Extension::CodexModels
        | Extension::Commands
        | Extension::Deepseek
        | Extension::Facts
        | Extension::Handoff
        | Extension::Instructions
        | Extension::Messenger
        | Extension::Models
        | Extension::Openai
        | Extension::Preview
        | Extension::Providers
        | Extension::Stop
        | Extension::Tools
        | Extension::Usage
        | Extension::Woodpecker => {
            let reason = format!("{} does not render", modules::file(extension));
            let error = io::Error::other(reason);
            return Err(error);
        }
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
        Extension::Help => ("help-view", args),
        Extension::Theme => ("theme", args),
        Extension::Statusline => ("render-statusline", &[][..]),
    };
    let values = strings(args);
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
            crate::selection::gesture(input).map_err(io::Error::other)?;
        }
        Extension::Keybindings => {
            crate::editor::binding(input).map_err(io::Error::other)?;
        }
        Extension::Activityline
        | Extension::Messages
        | Extension::Block
        | Extension::Statusline => {}
        Extension::Interface if args == ["loading"] => {}
        Extension::Interface if args == ["selection-style"] => {
            crate::selection::style(input).map_err(io::Error::other)?;
        }
        Extension::Interface if args == ["message-pending-style"] => {
            crate::capabilities::render::roles(input).map_err(io::Error::other)?;
        }
        _ if input.is_empty() => {
            let reason = format!("{}: expected nonempty text", modules::file(extension));
            let error = io::Error::other(reason);
            return Err(error);
        }
        Extension::Accounts
        | Extension::Adapter
        | Extension::Agent
        | Extension::ClaudeAgent
        | Extension::Builtins
        | Extension::Codex
        | Extension::CodexModels
        | Extension::Commands
        | Extension::Config
        | Extension::Deepseek
        | Extension::Facts
        | Extension::Handoff
        | Extension::Help
        | Extension::Instructions
        | Extension::Interface
        | Extension::Messenger
        | Extension::Models
        | Extension::Openai
        | Extension::Preview
        | Extension::Providers
        | Extension::Input
        | Extension::Stop
        | Extension::ToolView
        | Extension::Tools
        | Extension::Usage
        | Extension::Woodpecker => {}
    }
    Ok(())
}

async fn observe(renderer: &Renderer) -> Result<Vec<Script>, String> {
    let extension = renderer.extension;
    if !matches!(extension, Extension::Block) {
        return modules::scripts(extension, &renderer.directory)
            .await
            .map_err(|error| source_failure(&renderer.path, &error));
    }
    let Some(name) = renderer.path.file_name().and_then(std::ffi::OsStr::to_str) else {
        let file = renderer.path.display();
        return Err(format!("Invalid renderer name: {file}"));
    };
    match config::source(&renderer.path, name).await {
        Ok(scripts) if scripts.is_empty() => {
            let file = renderer.path.display();
            Err(format!("Missing renderer: {file}"))
        }
        Ok(scripts) => Ok(scripts),
        Err(error) => {
            let reason = source_failure(&renderer.path, &error);
            Err(reason)
        }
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
                    let previous = std::mem::replace(&mut renderer.active, candidate.engine);
                    renderer.fallback = Some(previous);
                    renderer.generation += 1;
                    renderer.failure = None;
                    renderer.working = candidate.sources;
                }
                Err(error) => {
                    let name = modules::file(renderer.extension);
                    diagnostics::extension(name, "reload", "extension rejected");
                    let reason = error.to_string();
                    renderer.failure = Some(reason);
                }
            }
            return;
        }
        let revision = watch::after(&mut renderer.changes, renderer.revision).await;
        let observed = observe(renderer).await;
        renderer.revision = Some(revision);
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
        let extension = renderer.extension;
        let arguments = args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>();
        let working = renderer.working.clone();
        let evaluation = trial(extension, scripts, working, arguments);
        let task = tokio::spawn(evaluation);
        renderer.pending = Some(task);
    }
}

pub fn renderer(directory: &path::Path, extension: Extension) -> io::Result<Renderer> {
    let changes = watch::extensions(directory).map_err(io::Error::other)?;
    connected(directory, extension, &changes)
}

pub fn connected(
    directory: &path::Path,
    extension: Extension,
    changes: &Changes,
) -> io::Result<Renderer> {
    let scripts = modules::bundled(extension);
    let active = compile(&scripts)?;
    connected_sources(directory, extension, changes, scripts, active)
}

pub async fn bundled(
    directory: &path::Path,
    extension: Extension,
    changes: &Changes,
) -> io::Result<Renderer> {
    let root = directory.to_owned();
    let updates = changes.clone();
    tokio::task::spawn_blocking(move || connected(&root, extension, &updates))
        .await
        .map_err(io::Error::other)?
}

fn source_failure(file: &path::Path, error: &io::Error) -> String {
    format!("{}: {error}", file.display())
}

pub async fn replacement(
    directory: &path::Path,
    extension: Extension,
    changes: &Changes,
    sources: io::Result<Vec<Script>>,
) -> io::Result<Renderer> {
    let (reason, observed) = match sources {
        Ok(scripts) if !modules::customized(&scripts) => {
            return bundled(directory, extension, changes).await;
        }
        Ok(scripts) => match startup(extension, &scripts).await {
            Ok(prepared) => {
                let active = prepared.engine;
                return connected_sources(directory, extension, changes, scripts, active);
            }
            Err(error) => (error.to_string(), Ok(scripts)),
        },
        Err(error) => {
            let path = modules::location(extension, directory)?;
            let reason = source_failure(&path, &error);
            (reason.clone(), Err(reason))
        }
    };
    let name = modules::file(extension);
    diagnostics::extension(name, "load", "extension rejected");
    let fallback = bundled(directory, extension, changes).await?;
    Ok(Renderer {
        failure: Some(reason),
        observed,
        ..fallback
    })
}

fn suspects(extension: Extension, scripts: &[Script], working: &[Script]) -> String {
    let files = config::changed(scripts, working);
    if files.is_empty() {
        return modules::file(extension).to_owned();
    }
    files.join(", ")
}

async fn supervised<T, Work>(suspects: String, work: Work) -> io::Result<T>
where
    T: Send + 'static,
    Work: FnOnce(Engine) -> io::Result<T> + Send + 'static,
{
    let engine = Engine::new();
    let control = engine.get_thread_state_controller();
    watchdog::run(control, move || work(engine))
        .await
        .map_err(|error| io::Error::other(format!("{suspects}: {error}")))?
}

async fn trial(
    extension: Extension,
    scripts: Vec<Script>,
    working: Vec<Script>,
    args: Vec<String>,
) -> io::Result<Prepared> {
    let names = suspects(extension, &scripts, &working);
    supervised(names, move |mut engine| {
        load(&mut engine, &scripts)?;
        let values = args.iter().map(String::as_str).collect::<Vec<_>>();
        probe(extension, &mut engine, &values)?;
        Ok(Prepared {
            engine,
            sources: scripts,
        })
    })
    .await
}

async fn startup(extension: Extension, scripts: &[Script]) -> io::Result<Prepared> {
    let candidate = scripts.to_vec();
    let working = modules::bundled(extension);
    let args = Vec::new();
    let evaluation = trial(extension, candidate, working, args);
    Box::pin(evaluation).await
}

fn connected_sources(
    directory: &path::Path,
    extension: Extension,
    changes: &Changes,
    scripts: Vec<Script>,
    active: Engine,
) -> io::Result<Renderer> {
    Ok(Renderer {
        active,
        changes: changes.clone(),
        directory: directory.to_owned(),
        extension,
        failure: None,
        fallback: None,
        generation: 0,
        working: scripts.clone(),
        observed: Ok(scripts),
        path: modules::location(extension, directory)?,
        pending: None,
        revision: None,
    })
}

fn drawn(
    engine: &mut Engine,
    function: &str,
    args: Vec<SteelVal>,
    colors: &crate::theme::Palette,
    width: usize,
) -> io::Result<Vec<ratatui::text::Line<'static>>> {
    let result = engine
        .call_function_by_name_with_args(function, args)
        .map_err(|error| {
            let reason = error.to_string();
            io::Error::other(reason)
        })?;
    crate::capabilities::render::draw(&result, colors, width).map_err(io::Error::other)
}

pub fn help_card(
    renderer: &mut Renderer,
    colors: &crate::theme::Palette,
    width: usize,
) -> io::Result<Vec<ratatui::text::Line<'static>>> {
    let args = Vec::new();
    drawn(&mut renderer.active, "help-card", args, colors, width)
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
    drawn(&mut renderer.active, "render-markdown", args, colors, width)
}

pub fn tool_card(
    renderer: &mut Renderer,
    event: &serde_json::Value,
    colors: &crate::theme::Palette,
    width: usize,
) -> Result<Vec<ratatui::text::Line<'static>>, io::Error> {
    let value = crate::capabilities::render::data(event);
    drawn(
        &mut renderer.active,
        "tool-card",
        vec![value],
        colors,
        width,
    )
}

pub fn activity(
    renderer: &mut Renderer,
    event: &serde_json::Value,
    colors: &crate::theme::Palette,
    width: usize,
) -> io::Result<Vec<ratatui::text::Line<'static>>> {
    let value = crate::capabilities::render::data(event);
    recover(renderer, |engine| {
        let args = vec![value.clone()];
        drawn(engine, "render-activityline", args, colors, width)
    })
}

fn caption(
    renderer: &mut Renderer,
    function: &str,
    values: &[&str],
    colors: &crate::theme::Palette,
    width: usize,
) -> io::Result<ratatui::text::Line<'static>> {
    recover(renderer, |engine| {
        let args = strings(values);
        let lines = drawn(engine, function, args, colors, width)?;
        lines
            .into_iter()
            .next()
            .ok_or_else(|| io::Error::other(format!("{function}: expected one row")))
    })
}

pub fn working(
    renderer: &mut Renderer,
    status: [&str; 2],
    colors: &crate::theme::Palette,
    width: usize,
) -> io::Result<ratatui::text::Line<'static>> {
    caption(renderer, "render-working", &status, colors, width)
}

pub fn scroll_label(
    renderer: &mut Renderer,
    messages: usize,
    colors: &crate::theme::Palette,
    room: u16,
) -> io::Result<ratatui::text::Line<'static>> {
    let count = messages.to_string();
    let columns = room.to_string();
    let values = [count.as_str(), columns.as_str()];
    let width = usize::from(room);
    caption(renderer, "render-scroll-label", &values, colors, width)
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
    let root = layout.directory.clone();
    let file = format!("{name}.scm");
    let path = root.join(file);
    let changes = layout.changes.clone();
    let pending = tokio::task::spawn_blocking(move || {
        let mut renderer = connected(&root, Extension::Block, &changes)?;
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
            let name = modules::file(renderer.extension);
            diagnostics::extension(name, "render", "extension rejected");
            let reason = error.to_string();
            renderer.failure = Some(reason);
        }
    }
    if let Some(mut previous) = renderer.fallback.take() {
        match evaluate(&mut previous) {
            Ok(value) => {
                renderer.active = previous;
                renderer.generation += 1;
                return Ok(value);
            }
            Err(error) => tracing::warn!(%error),
        }
    }
    let scripts = modules::bundled(renderer.extension);
    let mut bundled = compile(&scripts)?;
    let value = evaluate(&mut bundled)?;
    renderer.active = bundled;
    renderer.generation += 1;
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
        provider.name.clone(),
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
        SteelVal::StringV(provider.name.clone().into()),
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

fn model_policy(mut engine: Engine, sources: &[Script]) -> io::Result<(Engine, Vec<Provider>)> {
    load(&mut engine, sources)?;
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
    let details = details(&mut settings.policy, &configured)?;
    let before = active(settings);
    settings.details = details;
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
    let sources = modules::bundled(Extension::Config);
    let engine = Engine::new();
    let (mut policy, presets) = model_policy(engine, &sources)?;
    let preset = selected(&mut policy, &presets, None)?;
    let details = details(&mut policy, &preset)?;
    Ok(Settings {
        details,
        directory: directory.to_owned(),
        preset,
        thinking: None,
        presets,
        initialized: false,
        policy,
        error: None,
        working: sources.clone(),
        observed: sources,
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
    let directory = settings.directory.clone();
    let observed = settings.observed.clone();
    let working = settings.working.clone();
    let current = settings.initialized.then(|| settings.preset.clone());
    let thinking = settings.thinking.clone();
    let task = tokio::spawn(async move {
        let candidate = modules::scripts(Extension::Config, &directory).await?;
        if candidate == observed {
            return Ok(None);
        }
        let names = suspects(Extension::Config, &candidate, &working);
        supervised(names, move |engine| {
            let (mut engine, presets) = model_policy(engine, &candidate)?;
            let previous = current.as_ref();
            let active = selected(&mut engine, &presets, previous)?;
            let details = details(&mut engine, &active)?;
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
                details,
                issue,
                prepared,
                presets,
                thinking,
            };
            let ready = Some(selection);
            Ok(ready)
        })
        .await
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
            settings.working.clone_from(&selection.prepared.sources);
            settings.observed = selection.prepared.sources;
            settings.details = selection.details;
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
