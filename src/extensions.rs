use crate::config::{Script, embedded, evaluate};
use crate::provider::{self, Provider};
use std::{io, path, time::Duration};
use steel::steel_vm::register_fn::RegisterFn as _;
use steel::{rvals::SteelVal, steel_vm::engine::Engine};
use tokio::time;

const CODEX_LEVELS: &str = include_str!("../extensions/providers/codex.scm");

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
pub enum Extension {
    Activity,
    Adapter,
    Agent,
    Builtins,
    Commands,
    Config,
    Facts,
    Handoff,
    Instructions,
    Interface,
    Keybindings,
    Layout,
    Lifecycle,
    Models,
    Mouse,
    Preview,
    Prompt,
    Responses,
    Statusline,
    Stop,
    Theme,
    ToolView,
    Tools,
}

pub struct Renderer {
    active: Engine,
    extension: Extension,
    failed: bool,
    fallback: Option<Engine>,
    observed: Result<Vec<Script>, io::ErrorKind>,
    path: path::PathBuf,
    pending: Option<tokio::task::JoinHandle<io::Result<Engine>>>,
    poll: time::Interval,
    snapshot: tokio::sync::watch::Receiver<SteelVal>,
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
            read_profile(&active)?;
            if render(Extension::Config, &mut active, &[]).is_none() {
                let error = io::Error::other("config.scm: expected boolean spinner");
                return Err(error);
            }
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
pub fn failed(renderer: &Renderer) -> bool {
    renderer.failed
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
        Extension::Activity => "activity.scm",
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
        Extension::Prompt => "prompt.scm",
        Extension::Responses => "responses.scm",
        Extension::Statusline => "statusline.scm",
        Extension::Stop => "stop.scm",
        Extension::Theme => "theme.scm",
        Extension::ToolView => "tool-view.scm",
        Extension::Tools => "tools.scm",
    }
}

fn render(extension: Extension, engine: &mut Engine, args: &[&str]) -> Option<String> {
    let (function, args) = match extension {
        Extension::Config => {
            if let Err(error) = read_profile(engine) {
                tracing::error!(%error);
                return None;
            }
            return match engine.extract_value("spinner") {
                Ok(SteelVal::BoolV(enabled)) => {
                    let state = enabled.to_string();
                    Some(state)
                }
                _ => None,
            };
        }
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
            return None;
        }
        Extension::Activity => ("render-activity", args),
        Extension::Mouse => ("on-mouse", args),
        Extension::Keybindings => ("on-input", args),
        Extension::Builtins => ("route-command", args),
        Extension::Interface => ("interface", args),
        Extension::Layout => ("layout", args),
        Extension::Prompt => ("render-prompt", args),
        Extension::Responses => ("render-response", args),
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
    let result = engine.call_function_by_name_with_args(function, values);
    let Ok(SteelVal::StringV(text)) = result else {
        return None;
    };
    let input = text.as_str();
    validate(extension, args, input)
}

fn validate(extension: Extension, args: &[&str], input: &str) -> Option<String> {
    match extension {
        Extension::Layout => {
            let Ok(_spacing) = crate::theme::spacing(input) else {
                return None;
            };
        }
        Extension::Responses => {
            let Ok(_layout) = crate::theme::layout(input) else {
                return None;
            };
        }
        Extension::Theme => {
            let Ok(_palette) = crate::theme::parse(input) else {
                return None;
            };
        }
        Extension::Mouse => {
            let Ok(_action) = crate::selection::action(input) else {
                return None;
            };
        }
        Extension::Keybindings => {
            let Ok(_binding) = crate::editor::binding(input) else {
                return None;
            };
        }
        Extension::Activity => {}
        Extension::Interface if args == ["loading"] => {}
        Extension::Interface if args == ["selection-style"] => {
            let Ok(_modifier) = crate::selection::style(input) else {
                return None;
            };
        }
        _ if input.is_empty() => return None,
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
        | Extension::Prompt
        | Extension::Statusline
        | Extension::Stop
        | Extension::ToolView
        | Extension::Tools => {}
    }
    let output = input.to_owned();
    Some(output)
}

#[must_use]
pub fn source(extension: Extension) -> &'static str {
    match extension {
        Extension::Activity => include_str!("../extensions/activity.scm"),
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
        Extension::Prompt => include_str!("../extensions/prompt.scm"),
        Extension::Responses => include_str!("../extensions/responses.scm"),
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
            renderer.failed = true;
            match outcome {
                Ok(candidate) => {
                    let previous = std::mem::replace(&mut renderer.active, candidate);
                    renderer.fallback = Some(previous);
                    renderer.failed = false;
                }
                Err(error) => tracing::warn!(%error),
            }
            return;
        }
        renderer.poll.tick().await;
        let observed = match crate::config::source(&renderer.path).await {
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
                let kind = error.kind();
                Err(kind)
            }
        };
        if observed == renderer.observed {
            continue;
        }
        renderer.observed = observed;
        let Ok(code) = &renderer.observed else {
            renderer.failed = true;
            return;
        };
        let scripts = code.clone();
        let snapshot = renderer.snapshot.clone();
        let extension = renderer.extension;
        let arguments = args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>();
        let task = tokio::task::spawn_blocking(move || {
            let mut candidate = compile(&scripts, &snapshot, extension)?;
            let values = arguments.iter().map(String::as_str).collect::<Vec<_>>();
            if render(extension, &mut candidate, &values).is_none() {
                let error = io::Error::other("Invalid extension renderer");
                return Err(error);
            }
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

pub fn connected_sources(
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
        failed: false,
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

pub fn text(renderer: &mut Renderer, args: &[&str]) -> String {
    if let Some(value) = render(renderer.extension, &mut renderer.active, args) {
        return value;
    }
    renderer.failed = true;
    if let Some(mut previous) = renderer.fallback.take()
        && let Some(value) = render(renderer.extension, &mut previous, args)
    {
        renderer.active = previous;
        return value;
    }
    let code = source(renderer.extension);
    let bundled = [embedded(code)];
    let Ok(mut embedded) = compile(&bundled, &renderer.snapshot, renderer.extension) else {
        return "Invalid embedded renderer".to_owned();
    };
    let Some(value) = render(renderer.extension, &mut embedded, args) else {
        return "Embedded renderer failed".to_owned();
    };
    renderer.active = embedded;
    value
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
