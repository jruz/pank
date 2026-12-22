use crate::config::{Script, embedded, evaluate};
use crate::provider::{self, Provider};
use std::{io, path, time::Duration};
use steel::steel_vm::register_fn::RegisterFn as _;
use steel::{rvals::SteelVal, steel_vm::engine::Engine};
use tokio::time;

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
    Mouse,
    Preview,
    Prompt,
    Responses,
    Status,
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

pub struct Settings {
    active: Provider,
    error: Option<String>,
    initialized: bool,
    observed: Vec<Script>,
    path: path::PathBuf,
    pending: Option<tokio::task::JoinHandle<io::Result<Option<Selection>>>>,
    policy: Engine,
    preparation_revision: usize,
    revision: usize,
}

struct Selection {
    active: Provider,
    prepared: Prepared,
}

pub struct Prepared {
    engine: Engine,
    sources: Vec<Script>,
}

#[derive(Debug, thiserror::Error)]
pub enum ContextError {
    #[error("status.scm: worker-context failed: {0}")]
    Execution(String),
    #[error("status.scm: expected a worker context style and description")]
    Shape,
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
pub fn active(settings: &Settings) -> &Provider {
    &settings.active
}
#[must_use]
pub fn error(settings: &Settings) -> Option<&str> {
    settings.error.as_deref()
}

fn compile(
    sources: &[Script],
    snapshot: &tokio::sync::watch::Receiver<SteelVal>,
    extension: Extension,
) -> io::Result<Engine> {
    let mut engine = Engine::new();
    crate::capabilities::render::register(&mut engine);
    let facts = snapshot.clone();
    engine.register_fn("ui-snapshot", move || facts.borrow().clone());
    let api = include_str!("capabilities/ui.scm");
    let entries = Vec::<SteelVal>::new().into_iter().collect();
    let empty = SteelVal::ListV(entries);
    engine.register_value("subagents", empty);
    let api = embedded(api);
    evaluate(&mut engine, api)?;
    if matches!(extension, Extension::Status) {
        let code = include_str!("../extensions/usage.scm");
        let script = embedded(code);
        evaluate(&mut engine, script)?;
    }
    if matches!(extension, Extension::Config) {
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
        Extension::Mouse => "mouse.scm",
        Extension::Preview => "preview.scm",
        Extension::Prompt => "prompt.scm",
        Extension::Responses => "responses.scm",
        Extension::Status => "status.scm",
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
        Extension::Status
            if matches!(
                engine.extract_value("render-status"),
                Ok(SteelVal::Closure(_))
            ) =>
        {
            ("render-status", args)
        }
        Extension::Status => ("render-dashboard", &[][..]),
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
        | Extension::Lifecycle
        | Extension::Preview
        | Extension::Prompt
        | Extension::Status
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
        Extension::Mouse => include_str!("../extensions/mouse.scm"),
        Extension::Preview => crate::hooks::PREVIEW,
        Extension::Prompt => include_str!("../extensions/prompt.scm"),
        Extension::Responses => include_str!("../extensions/responses.scm"),
        Extension::Status => include_str!("../extensions/status.scm"),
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
                if matches!(renderer.extension, Extension::Status | Extension::Builtins)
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
    let delay = Duration::from_millis(250);
    let mut poll = time::interval(delay);
    poll.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
    let code = source(extension);
    let text = vec![embedded(code)];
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

pub fn worker_context(
    status: &mut Renderer,
    row: &mut serde_json::Value,
) -> Result<(), ContextError> {
    let count = row
        .pointer("/arguments/tokens")
        .filter(|item| !item.is_null());
    if let Some(tokens) = count {
        let value = tokens.to_string();
        apply_context(status, row, &value)?;
    }
    Ok(())
}

fn apply_context(
    status: &mut Renderer,
    row: &mut serde_json::Value,
    tokens: &str,
) -> Result<(), ContextError> {
    let text = tokens.trim_matches('"');
    let value = text.into();
    let argument = SteelVal::StringV(value);
    let outcome = status
        .active
        .call_function_by_name_with_args("worker-context", vec![argument]);
    let label = match outcome {
        Ok(SteelVal::StringV(label)) => label,
        Ok(_) => return Err(ContextError::Shape),
        Err(error) => {
            let message = error.to_string();
            let failure = ContextError::Execution(message);
            return Err(failure);
        }
    };
    let (level, context) = label
        .split_once('\n')
        .filter(|(style, description)| !style.is_empty() && !description.is_empty())
        .ok_or(ContextError::Shape)?;
    let fields = row.as_object_mut().ok_or(ContextError::Shape)?;
    let level_key = String::from("level");
    let context_key = String::from("context");
    let style = serde_json::Value::from(level);
    let description = serde_json::Value::from(context);
    fields.insert(level_key, style);
    fields.insert(context_key, description);
    Ok(())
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

fn selected(
    policy: &mut Engine,
    current: Option<&Provider>,
    advance: bool,
) -> io::Result<Provider> {
    let name = match current {
        Some(current) => {
            let backend = provider::label(current).to_ascii_lowercase();
            format!("{backend}/{}:{}", current.model, current.effort)
        }
        None => String::new(),
    };
    let models = policy.extract_value("models").map_err(io::Error::other)?;
    let args = vec![
        models,
        SteelVal::StringV(name.into()),
        SteelVal::BoolV(advance),
    ];
    let result = policy
        .call_function_by_name_with_args("select-model", args)
        .map_err(|error| io::Error::other(format!("config.scm: select-model failed: {error}")))?;
    let SteelVal::StringV(value) = result else {
        let error = io::Error::other("config.scm: select-model must return a preset");
        return Err(error);
    };
    provider::preset(&value).map_err(io::Error::other)
}

fn model_policy(sources: &[Script]) -> io::Result<Engine> {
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
    for value in models.iter() {
        let SteelVal::StringV(preset) = value else {
            let error = io::Error::other("config.scm: models must contain preset strings");
            return Err(error);
        };
        if let Err(reason) = provider::preset(preset) {
            let message = format!("config.scm: invalid preset {preset:?}: {reason}");
            let error = io::Error::other(message);
            return Err(error);
        }
    }
    Ok(engine)
}

pub fn cycle(settings: &mut Settings) -> bool {
    let current = Some(&settings.active);
    match selected(&mut settings.policy, current, true) {
        Ok(next) if settings.error.is_none() => {
            let changed = next != settings.active;
            settings.active = next;
            if changed {
                settings.revision += 1;
            }
            changed
        }
        Ok(_) => false,
        Err(error) => {
            let reason = error.to_string();
            settings.error = Some(reason);
            false
        }
    }
}

pub fn settings() -> io::Result<Settings> {
    let sources = vec![embedded(source(Extension::Config))];
    let mut policy = model_policy(&sources)?;
    let active = selected(&mut policy, None, false)?;
    let root = crate::config::directory().map_err(io::Error::other)?;
    Ok(Settings {
        active,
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
    let observed = settings.observed.clone();
    let current = settings.initialized.then(|| settings.active.clone());
    let task = tokio::spawn(async move {
        let bundled = source(Extension::Config);
        let mut candidate = vec![embedded(bundled)];
        let scripts = crate::config::source(&path).await?;
        let overrides = crate::config::overrides(scripts, bundled);
        candidate.extend(overrides);
        if candidate == observed {
            return Ok(None);
        }
        tokio::task::spawn_blocking(move || {
            let mut engine = model_policy(&candidate)?;
            let previous = current.as_ref();
            let active = selected(&mut engine, previous, false)?;
            let prepared = Prepared {
                engine,
                sources: candidate,
            };
            let selection = Selection { active, prepared };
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
                let failure = io::Error::other(error);
                Err(failure)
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
            settings.observed = selection.prepared.sources;
            settings.error = None;
            settings.initialized = true;
            settings.policy = selection.prepared.engine;
            let different = settings.active != selection.active;
            settings.active = selection.active;
            different
        }
        Ok(None) => {
            settings.initialized = true;
            false
        }
        Err(error) => {
            settings.observed.clear();
            let reason = error.to_string();
            settings.error = Some(reason);
            false
        }
    }
}
