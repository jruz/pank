use crate::config::{self, Script, evaluate};
use crate::modules::{self, Extension};
use crate::provider::{self, Provider};
use crate::watch::{self, Changes};
use crate::watchdog;
use crate::{diagnostics, roles};
use std::{io, path, time::Duration};
use steel::{rvals::SteelVal, steel_vm::engine::Engine};

const PATIENCE: Duration = Duration::from_millis(200);

struct Version {
    customized: bool,
    engine: Engine,
}

pub struct Renderer {
    active: Option<Version>,
    changes: Changes,
    directory: path::PathBuf,
    extension: Extension,
    failure: Option<String>,
    fallback: Option<Version>,
    generation: usize,
    observed: Result<Vec<Script>, String>,
    path: path::PathBuf,
    patience: Duration,
    pending: Option<tokio::task::JoinHandle<io::Result<Prepared>>>,
    revision: Option<u64>,
    suspended: Option<watchdog::Supervision<Engine>>,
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
    pub cache_seconds: Option<u32>,
    pub context: Option<u32>,
    pub label: String,
}

pub struct Settings {
    details: Details,
    directory: path::PathBuf,
    edit_strategy: crate::edit::Strategy,
    error: Option<SelectionIssue>,
    initialized: bool,
    observed: Vec<Script>,
    pending: Option<tokio::task::JoinHandle<io::Result<Option<Selection>>>>,
    policy: Engine,
    preparation_revision: usize,
    preset: Provider,
    presets: Vec<Provider>,
    request_retries: u32,
    response_timeout: Option<std::time::Duration>,
    resume_after_limit: bool,
    revision: usize,
    role: Option<roles::Role>,
    thinking: Option<provider::ThinkingLevel>,
    working: Vec<Script>,
}

struct ModelPolicy {
    active: Provider,
    engine: Engine,
    presets: Vec<Provider>,
    role: Option<roles::Role>,
}

struct Selection {
    active: Provider,
    details: Details,
    edit_strategy: crate::edit::Strategy,
    issue: Option<SelectionIssue>,
    prepared: Prepared,
    presets: Vec<Provider>,
    request_retries: u32,
    response_timeout: Option<std::time::Duration>,
    resume_after_limit: bool,
    role: Option<roles::Role>,
    thinking: Option<provider::ThinkingLevel>,
}

pub struct Prepared {
    engine: Engine,
    sources: Vec<Script>,
}

pub struct Initialization {
    outcome: io::Result<Prepared>,
    sources: Vec<Script>,
}

fn declared_roles(
    engine: &mut Engine,
    selected_role: Option<(&str, &config::Options)>,
) -> Result<crate::roles::Roles, crate::roles::Error> {
    let value = engine.extract_value("subagents").map_err(|error| {
        let reason = error.to_string();
        crate::roles::Error::Config(reason)
    })?;
    let roles = engine
        .call_function_by_name_with_args("subagent-presets", vec![value])
        .map_err(|error| {
            let reason = error.to_string();
            roles::Error::Config(reason)
        })?;
    crate::roles::parse(&roles, |name, preset| {
        let provider = match selected_role {
            Some((key, options)) if key == name => run_model(engine, preset, options),
            _ => resolve(engine, preset),
        }
        .map_err(|error| {
            let reason = error.to_string();
            roles::Error::Config(reason)
        })?;
        let context = context_window(engine, &provider).map_err(|error| {
            let reason = error.to_string();
            roles::Error::Config(reason)
        })?;
        Ok((provider, context))
    })
}

fn configured_role(
    engine: &mut Engine,
    options: &config::Options,
) -> Result<Option<roles::Role>, roles::Error> {
    let selected = match &options.role {
        None => engine.extract_value("role"),
        Some(name) => {
            let value = name.clone().into();
            let key = SteelVal::StringV(value);
            Ok(key)
        }
    };
    match selected {
        Ok(SteelVal::BoolV(false)) => Ok(None),
        Ok(SteelVal::StringV(name)) if !name.trim().is_empty() => {
            let key = name.as_str();
            let target = Some((key, options));
            let definitions = declared_roles(engine, target)?;
            roles::select(&definitions, key).map(Some)
        }
        _ => Err(roles::Error::Selection),
    }
}

#[must_use]
pub const fn edit_strategy(settings: &Settings) -> crate::edit::Strategy {
    settings.edit_strategy
}

fn selected_strategy(engine: &Engine) -> io::Result<crate::edit::Strategy> {
    use clap::ValueEnum as _;

    if let Some(strategy) = config::options().edit_strategy {
        return Ok(strategy);
    }
    let Ok(SteelVal::StringV(name)) = engine.extract_value("edit-strategy") else {
        let error = io::Error::other("config.scm: expected a string for edit-strategy");
        return Err(error);
    };
    crate::edit::Strategy::from_str(&name, false).map_err(|error| {
        let reason = format!("config.scm: edit-strategy: {error}");
        io::Error::other(reason)
    })
}

#[must_use]
pub const fn request_retries(settings: &Settings) -> u32 {
    settings.request_retries
}

fn selected_retries(engine: &Engine) -> io::Result<u32> {
    if let Ok(SteelVal::IntV(value)) = engine.extract_value("request-retries")
        && let Ok(count) = u32::try_from(value)
    {
        return Ok(count);
    }
    let error = io::Error::other("config.scm: request-retries must be zero or a positive integer");
    Err(error)
}

#[must_use]
pub const fn response_timeout(settings: &Settings) -> Option<std::time::Duration> {
    settings.response_timeout
}

fn selected_timeout(engine: &Engine) -> io::Result<Option<std::time::Duration>> {
    if let Ok(SteelVal::IntV(value)) = engine.extract_value("response-timeout")
        && let Ok(seconds) = u32::try_from(value)
    {
        let seconds = u64::from(seconds);
        let duration = std::time::Duration::from_secs(seconds);
        let limit = (seconds != 0).then_some(duration);
        return Ok(limit);
    }
    let error = io::Error::other("config.scm: response-timeout must be zero or a positive integer");
    Err(error)
}

#[must_use]
pub const fn resume_after_limit(settings: &Settings) -> bool {
    settings.resume_after_limit
}

fn selected_resume(engine: &Engine) -> io::Result<bool> {
    let Ok(SteelVal::BoolV(enabled)) = engine.extract_value("resume-after-limit") else {
        let error = io::Error::other("config.scm: expected boolean resume-after-limit");
        return Err(error);
    };
    Ok(enabled)
}

#[must_use]
pub fn role(settings: &Settings) -> Option<&roles::Role> {
    settings.role.as_ref()
}

pub fn roles(renderer: &mut Renderer) -> Result<crate::roles::Roles, crate::roles::Error> {
    let version = renderer.active.as_mut().ok_or_else(|| {
        let reason = "extension is not loaded".to_owned();
        crate::roles::Error::Config(reason)
    })?;
    declared_roles(&mut version.engine, None)
}

fn read_profile(engine: &Engine) -> io::Result<crate::instructions::Profile> {
    let scope = engine
        .extract_value("load-agents-md")
        .map_err(io::Error::other)?;
    let agents_md = roles::scope(&scope).map_err(io::Error::other)?;
    let prompt = match engine.extract_value("system-prompt") {
        Ok(SteelVal::StringV(value)) if !value.trim().is_empty() => value.to_string(),
        _ => {
            let error = io::Error::other("config.scm: expected nonempty system-prompt");
            return Err(error);
        }
    };
    let skills = roles::skill_settings(|key| {
        engine.extract_value(key).map_err(|error| {
            let message = format!("config.scm: {key}: {error}");
            roles::Error::Config(message)
        })
    })
    .map_err(io::Error::other)?;
    Ok(crate::instructions::Profile {
        agents_md,
        prompt,
        skills,
    })
}

pub fn launch_profile(
    settings: &Settings,
    config: &Renderer,
) -> io::Result<crate::instructions::Profile> {
    let base = match role(settings) {
        Some(named) => named.profile.clone(),
        None => profile(config)?,
    };
    run_profile(base)
}

fn run_profile(
    mut profile: crate::instructions::Profile,
) -> io::Result<crate::instructions::Profile> {
    let options = config::options();
    if let Some(text) = &options.system_prompt {
        if text.trim().is_empty() {
            let error = io::Error::other("expected nonempty --system-prompt");
            return Err(error);
        }
        profile.prompt.clone_from(text);
    }
    if options.no_system_prompt {
        profile.prompt.clear();
    }
    if let Some(scope) = &options.load_agents_md {
        profile.agents_md = match scope.as_str() {
            "true" => Some(crate::instructions::Scope::All),
            "false" => None,
            value => roles::scope_text(value).map_err(io::Error::other)?,
        };
    }
    if options.no_skills {
        profile.skills.discovery = crate::skills::Discovery::Disabled;
    }
    if !options.skills.is_empty() {
        profile.skills.paths.clone_from(&options.skills);
    }
    if !options.exclude_skills.is_empty() {
        profile.skills.excluded.clone_from(&options.exclude_skills);
    }
    profile.skills.inject |= options.inject_skills;
    Ok(profile)
}

pub fn preview_profile(settings: &Settings) -> io::Result<crate::instructions::Profile> {
    let base = match role(settings) {
        Some(named) => named.profile.clone(),
        None => read_profile(&settings.policy)?,
    };
    run_profile(base)
}

pub fn bindings(settings: &Settings) -> io::Result<std::collections::BTreeSet<String>> {
    let mut keys = std::collections::BTreeSet::new();
    for script in &settings.working {
        if let Script::Override { bundled, text, .. } = script
            && bundled == modules::source(Extension::Config)
        {
            let names = crate::overrides::names(text).map_err(|error| {
                let reason = error.to_string();
                io::Error::other(reason)
            })?;
            keys.extend(names);
        }
    }
    Ok(keys)
}

pub fn preview_roles(settings: &mut Settings) -> io::Result<Vec<String>> {
    if role(settings).is_some() {
        let empty = Vec::new();
        return Ok(empty);
    }
    let roles = declared_roles(&mut settings.policy, None).map_err(io::Error::other)?;
    let names = roles.into_keys().collect();
    Ok(names)
}

pub fn available_models(settings: &mut Settings) -> io::Result<String> {
    let args = Vec::new();
    let result = settings
        .policy
        .call_function_by_name_with_args("available-models", args)
        .map_err(io::Error::other)?;
    let SteelVal::StringV(text) = result else {
        let error = io::Error::other("models.scm: expected model list");
        return Err(error);
    };
    let models = text.to_string();
    Ok(models)
}

pub fn profile(config: &Renderer) -> io::Result<crate::instructions::Profile> {
    let version = config
        .active
        .as_ref()
        .ok_or_else(|| io::Error::other("config.scm: extension is not loaded"))?;
    read_profile(&version.engine)
}

pub fn initialization(
    config: &Renderer,
) -> futures_util::future::BoxFuture<'static, io::Result<Option<Initialization>>> {
    let directory = config.directory.clone();
    let extension = config.extension;
    Box::pin(async move {
        let sources = modules::scripts(extension, &directory).await?;
        if !modules::customized(&sources) {
            return Ok(None);
        }
        let outcome = startup(extension, &sources).await;
        let ready = Some(Initialization { outcome, sources });
        Ok(ready)
    })
}

pub fn initialized(config: &mut Renderer, initialization: Option<Initialization>) {
    let Some(Initialization { outcome, sources }) = initialization else {
        return;
    };
    config.observed = Ok(sources);
    match outcome {
        Ok(prepared) => accept(config, prepared),
        Err(error) => reject(config, "load", &error),
    }
}

pub async fn initialize(config: &mut Renderer) -> io::Result<()> {
    let initialization = initialization(config).await?;
    initialized(config, initialization);
    match failure(config) {
        Some(reason) => {
            let description = reason.to_owned();
            let error = io::Error::other(description);
            Err(error)
        }
        None => Ok(()),
    }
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
        provider.effort_source = None;
    }
    provider
}

#[must_use]
pub fn presets(settings: &Settings) -> &[Provider] {
    &settings.presets
}

#[must_use]
pub fn model_details(settings: &Settings) -> &Details {
    &settings.details
}

fn optional_count(
    policy: &mut Engine,
    function: &str,
    args: &[&str],
    label: &str,
) -> io::Result<Option<u32>> {
    let values = strings(args);
    let result = policy
        .call_function_by_name_with_args(function, values)
        .map_err(io::Error::other)?;
    if result == SteelVal::BoolV(false) {
        return Ok(None);
    }
    let SteelVal::StringV(value) = result else {
        let reason = format!("{function} must return a count or #f");
        let error = io::Error::other(reason);
        return Err(error);
    };
    let count = value.parse::<std::num::NonZeroU32>().map_err(|error| {
        let reason = format!("invalid {label} {value}: {error}");
        io::Error::other(reason)
    })?;
    let size = count.get();
    let positive = Some(size);
    Ok(positive)
}

fn context_window(policy: &mut Engine, provider: &Provider) -> io::Result<Option<u32>> {
    let args = [provider.name.as_str(), provider.model.as_str()];
    optional_count(policy, "model-context", &args, "model context window")
}

fn cache_seconds(policy: &mut Engine, provider: &Provider) -> io::Result<Option<u32>> {
    let args = [provider.name.as_str()];
    optional_count(policy, "provider-cache-seconds", &args, "cache-seconds")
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
        cache_seconds: cache_seconds(policy, provider)?,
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
    if matches!(extension, Extension::Mouse) {
        scroll_lines_value(engine)?;
    }
    if matches!(extension, Extension::Activityline) {
        linger_value(engine)?;
        return probe_view(engine, "render-activityline", vec![SteelVal::BoolV(false)]);
    }
    if matches!(extension, Extension::Input) {
        let working = strings(&["streaming", "0"]);
        probe_view(engine, "render-working", working)?;
        let label = strings(&["1", "80"]);
        probe_view(engine, "render-scroll-label", label)?;
    }
    render(extension, engine, args)?;
    if matches!(extension, Extension::Config)
        && let Err(error) = declared_roles(engine, None)
    {
        tracing::debug!(%error, "Invalid subagents");
    }
    Ok(())
}

fn spinner(engine: &Engine) -> io::Result<String> {
    read_profile(engine)?;
    selected_retries(engine)?;
    selected_resume(engine)?;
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
        | Extension::Agy
        | Extension::ClaudeAgent
        | Extension::Codex
        | Extension::CodexModels
        | Extension::Commands
        | Extension::Deepseek
        | Extension::DeepseekAccount
        | Extension::Exa
        | Extension::Facts
        | Extension::Handoff
        | Extension::Instructions
        | Extension::Mcp
        | Extension::Messenger
        | Extension::Models
        | Extension::Openai
        | Extension::Preview
        | Extension::Providers
        | Extension::Lifecycle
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
        Extension::Context => ("context-view", args),
        Extension::Help => ("help-view", args),
        Extension::Sessions => ("sessions-view", args),
        Extension::Theme => ("theme-source", args),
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
        | Extension::Agy
        | Extension::ClaudeAgent
        | Extension::Builtins
        | Extension::Codex
        | Extension::CodexModels
        | Extension::Commands
        | Extension::Config
        | Extension::Context
        | Extension::Deepseek
        | Extension::DeepseekAccount
        | Extension::Exa
        | Extension::Facts
        | Extension::Handoff
        | Extension::Help
        | Extension::Instructions
        | Extension::Interface
        | Extension::Mcp
        | Extension::Messenger
        | Extension::Models
        | Extension::Openai
        | Extension::Preview
        | Extension::Providers
        | Extension::Input
        | Extension::Sessions
        | Extension::Lifecycle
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

fn accept(renderer: &mut Renderer, candidate: Prepared) {
    let version = Version {
        customized: modules::customized(&candidate.sources),
        engine: candidate.engine,
    };
    renderer.fallback = renderer.active.replace(version);
    renderer.generation += 1;
    renderer.failure = None;
    renderer.patience = PATIENCE;
    renderer.suspended = None;
    renderer.working = candidate.sources;
}

fn reject(renderer: &mut Renderer, phase: &str, error: &io::Error) {
    let name = modules::file(renderer.extension);
    diagnostics::extension(name, phase, "extension rejected");
    let reason = error.to_string();
    renderer.failure = Some(reason);
}

fn resume(renderer: &mut Renderer, outcome: Result<Engine, watchdog::Error>) {
    renderer.suspended = None;
    renderer.generation += 1;
    match outcome {
        Ok(engine) => {
            renderer.patience *= 2;
            renderer.active = Some(Version {
                customized: true,
                engine,
            });
        }
        Err(error) => {
            let bundled = modules::bundled(renderer.extension);
            let files = suspects(renderer.extension, &renderer.working, &bundled);
            let failure = io::Error::other(format!("{files}: {error}"));
            reject(renderer, "render", &failure);
            if let Some(previous) = renderer.fallback.take() {
                renderer.active = Some(previous);
            }
        }
    }
}

async fn resumed(
    suspended: Option<&mut watchdog::Supervision<Engine>>,
) -> Result<Engine, watchdog::Error> {
    match suspended {
        Some(supervision) => watchdog::settled(supervision).await,
        None => std::future::pending().await,
    }
}

async fn evaluated(
    pending: Option<&mut tokio::task::JoinHandle<io::Result<Prepared>>>,
) -> io::Result<Prepared> {
    match pending {
        Some(task) => task.await.map_err(io::Error::other)?,
        None => std::future::pending().await,
    }
}

#[must_use]
pub fn evaluating(renderer: &Renderer) -> bool {
    renderer.pending.is_some()
}

pub async fn changed(renderer: &mut Renderer, args: &[&str]) {
    loop {
        let idle = renderer.pending.is_none();
        let revision = tokio::select! {
            biased;
            outcome = evaluated(renderer.pending.as_mut()) => {
                renderer.pending = None;
                match outcome {
                    Ok(candidate) => accept(renderer, candidate),
                    Err(error) => reject(renderer, "reload", &error),
                }
                return;
            }
            outcome = resumed(renderer.suspended.as_mut()) => {
                resume(renderer, outcome);
                return;
            }
            revision = watch::after(&mut renderer.changes, renderer.revision), if idle => revision,
        };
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
    let deferred = matches!(
        extension,
        Extension::Context
            | Extension::Help
            | Extension::Sessions
            | Extension::Mouse
            | Extension::Builtins
    );
    let active = if deferred {
        None
    } else {
        let engine = compile(&scripts)?;
        Some(engine)
    };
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
                let active = Some(prepared.engine);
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
    active: Option<Engine>,
) -> io::Result<Renderer> {
    let active = active.map(|engine| Version {
        customized: modules::customized(&scripts),
        engine,
    });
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
        patience: PATIENCE,
        pending: None,
        revision: None,
        suspended: None,
    })
}

fn drawn(
    engine: &mut Engine,
    function: &str,
    args: Vec<SteelVal>,
    colors: &crate::theme::Palette,
    width: usize,
) -> io::Result<crate::capabilities::render::Document> {
    let result = engine
        .call_function_by_name_with_args(function, args)
        .map_err(|error| {
            let reason = error.to_string();
            io::Error::other(reason)
        })?;
    crate::capabilities::render::document(&result, colors, width).map_err(io::Error::other)
}

fn drawing(
    function: &'static str,
    args: Vec<SteelVal>,
    colors: &crate::theme::Palette,
    width: usize,
) -> impl Fn(&mut Engine) -> io::Result<Vec<ratatui::text::Line<'static>>> + Clone + Send + 'static
{
    let palette = colors.clone();
    move |engine| {
        let values = args.clone();
        drawn(engine, function, values, &palette, width).map(|body| body.lines)
    }
}

pub fn help_card(
    renderer: &mut Renderer,
    colors: &crate::theme::Palette,
    width: usize,
) -> io::Result<Vec<ratatui::text::Line<'static>>> {
    let args = Vec::new();
    let card = drawing("help-card", args, colors, width);
    attempt(renderer, &card)
}

pub fn markdown(
    renderer: &mut Renderer,
    source: &str,
    colors: &crate::theme::Palette,
    width: usize,
) -> std::io::Result<crate::capabilities::render::Document> {
    let content = source.to_owned();
    let value = content.into();
    let args = vec![SteelVal::StringV(value)];
    let palette = colors.clone();
    let body = move |engine: &mut Engine| {
        let values = args.clone();
        drawn(engine, "render-markdown", values, &palette, width)
    };
    attempt(renderer, &body)
}

pub fn tool_card(
    renderer: &mut Renderer,
    event: &serde_json::Value,
    colors: &crate::theme::Palette,
    width: usize,
) -> Result<Vec<ratatui::text::Line<'static>>, io::Error> {
    let value = crate::capabilities::render::data(event);
    let card = drawing("tool-card", vec![value], colors, width);
    attempt(renderer, &card)
}

pub fn context_card(
    renderer: &mut Renderer,
    turn: &serde_json::Value,
    colors: &crate::theme::Palette,
    width: usize,
) -> io::Result<Vec<ratatui::text::Line<'static>>> {
    let value = crate::capabilities::render::data(turn);
    let card = drawing("context-card", vec![value], colors, width);
    attempt(renderer, &card)
}

pub fn session_card(
    renderer: &mut Renderer,
    session: &serde_json::Value,
    colors: &crate::theme::Palette,
    width: usize,
) -> io::Result<Vec<ratatui::text::Line<'static>>> {
    let value = crate::capabilities::render::data(session);
    let card = drawing("session-card", vec![value], colors, width);
    attempt(renderer, &card)
}

pub fn activity(
    renderer: &mut Renderer,
    event: &serde_json::Value,
    colors: &crate::theme::Palette,
    width: usize,
) -> io::Result<Vec<ratatui::text::Line<'static>>> {
    let value = crate::capabilities::render::data(event);
    let rows = drawing("render-activityline", vec![value], colors, width);
    recover(renderer, &rows)
}

fn scroll_lines_value(engine: &mut Engine) -> io::Result<std::num::NonZeroU16> {
    if let Ok(SteelVal::IntV(value)) = engine.extract_value("scroll-lines")
        && let Ok(count) = u16::try_from(value)
        && let Some(lines) = std::num::NonZeroU16::new(count)
    {
        return Ok(lines);
    }
    let error = io::Error::other("mouse.scm: scroll-lines must be an integer from 1 to 65535");
    Err(error)
}

pub fn scroll_lines(renderer: &mut Renderer) -> io::Result<std::num::NonZeroU16> {
    recover(renderer, &scroll_lines_value)
}

fn linger_value(engine: &mut Engine) -> io::Result<Duration> {
    let args = Vec::new();
    let Ok(SteelVal::IntV(value)) = engine.call_function_by_name_with_args("activity-linger", args)
    else {
        let error = io::Error::other("activityline.scm: expected whole activityline-seconds");
        return Err(error);
    };
    let whole = u32::try_from(value).map_err(|error| {
        let reason = format!("activityline.scm: invalid activityline-seconds {value}: {error}");
        io::Error::other(reason)
    })?;
    let seconds = u64::from(whole);
    let linger = Duration::from_secs(seconds);
    Ok(linger)
}

pub fn linger(renderer: &mut Renderer) -> io::Result<Duration> {
    recover(renderer, &linger_value)
}

fn caption(
    renderer: &mut Renderer,
    function: &'static str,
    values: &[&str],
    colors: &crate::theme::Palette,
    width: usize,
) -> io::Result<ratatui::text::Line<'static>> {
    let args = strings(values);
    let rows = drawing(function, args, colors, width);
    let first = move |engine: &mut Engine| {
        let lines = rows(engine)?;
        lines
            .into_iter()
            .next()
            .ok_or_else(|| io::Error::other(format!("{function}: expected one row")))
    };
    recover(renderer, &first)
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

pub fn api_key_names(renderer: &mut Renderer) -> io::Result<Vec<String>> {
    recover(renderer, &|engine| {
        let args = Vec::new();
        let names = string_value_with(engine, "api-key-names", args)?;
        let keys = names.lines().map(str::to_owned).collect();
        Ok(keys)
    })
}

pub fn api_key_panel(renderer: &mut Renderer, mode: &str) -> io::Result<String> {
    let args = strings(&[mode]);
    recover(renderer, &move |engine| {
        let values = args.clone();
        string_value_with(engine, "api-key-panel", values)
    })
}

pub fn api_key_card(
    renderer: &mut Renderer,
    row: &serde_json::Value,
    colors: &crate::theme::Palette,
    width: usize,
) -> io::Result<Vec<ratatui::text::Line<'static>>> {
    let value = crate::capabilities::render::data(row);
    let card = drawing("api-key-card", vec![value], colors, width);
    recover(renderer, &card)
}

pub fn completion_source(renderer: &mut Renderer, args: &[&str]) -> io::Result<String> {
    let values = strings(args);
    recover(renderer, &move |engine| {
        let values = values.clone();
        string_value_with(engine, "completion-source", values)
    })
}

pub fn herdr_report(
    renderer: &mut Renderer,
    mode: &str,
    armed: &str,
    state: crate::herdr::State,
) -> io::Result<crate::herdr::Report> {
    let activity = crate::herdr::activity(state);
    let values = strings(&[mode, armed, activity]);
    recover(renderer, &move |engine| {
        let arguments = values.clone();
        let label = string_value_with(engine, "herdr-prompt", arguments)?;
        crate::herdr::report(state, label)
    })
}

pub fn completion_action(
    renderer: &mut Renderer,
    args: &[&str],
) -> io::Result<Option<crate::editor::Completion>> {
    let values = strings(args);
    recover(renderer, &move |engine| {
        let values = values.clone();
        let name = string_value_with(engine, "on-completion-key", values)?;
        if name.is_empty() {
            return Ok(None);
        }
        clap::ValueEnum::from_str(&name, false)
            .map(Some)
            .map_err(io::Error::other)
    })
}

fn palette_args(palette: &crate::editor::Palette) -> Vec<SteelVal> {
    let query = crate::editor::draft(&palette.query);
    strings(&[query, &palette.offset.to_string()])
}

pub fn palette_action(
    renderer: &mut Renderer,
    palette: &crate::editor::Palette,
) -> io::Result<crate::editor::Shortcut> {
    let args = palette_args(palette);
    recover(renderer, &move |engine| {
        let args = args.clone();
        let action = string_value_with(engine, "palette-action", args)?;
        crate::editor::binding(&action).map_err(io::Error::other)
    })
}

pub fn palette_menu(
    renderer: &mut Renderer,
    palette: &crate::editor::Palette,
    colors: &crate::theme::Palette,
    width: usize,
) -> io::Result<Vec<ratatui::text::Line<'static>>> {
    let args = palette_args(palette);
    let menu = drawing("palette-menu", args, colors, width);
    recover(renderer, &menu)
}

pub fn completion_menu(
    renderer: &mut Renderer,
    choices: &[String],
    selected: &str,
    colors: &crate::theme::Palette,
    width: usize,
) -> io::Result<Vec<ratatui::text::Line<'static>>> {
    let names = choices.iter().map(String::as_str).collect::<Vec<_>>();
    let items = strings(&names).into_iter().collect();
    let selection = selected.to_owned().into();
    let args = vec![SteelVal::ListV(items), SteelVal::StringV(selection)];
    let menu = drawing("completion-menu", args, colors, width);
    recover(renderer, &menu)
}

fn string_value(engine: &mut Engine, function: &str) -> io::Result<String> {
    let args = Vec::new();
    string_value_with(engine, function, args)
}

fn string_value_with(
    engine: &mut Engine,
    function: &str,
    args: Vec<SteelVal>,
) -> io::Result<String> {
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
    recover(renderer, &layout_value)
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

fn original(extension: Extension) -> io::Result<Version> {
    let scripts = modules::bundled(extension);
    let engine = compile(&scripts)?;
    Ok(Version {
        customized: false,
        engine,
    })
}

fn attempt<Output, Evaluate>(renderer: &mut Renderer, evaluate: &Evaluate) -> io::Result<Output>
where
    Output: Send + 'static,
    Evaluate: Fn(&mut Engine) -> io::Result<Output> + Clone + Send + 'static,
{
    let version = match renderer.active.take() {
        Some(version) => version,
        None => original(renderer.extension)?,
    };
    if !version.customized {
        let bundled = renderer.active.insert(version);
        return evaluate(&mut bundled.engine);
    }
    let mut active = version.engine;
    let control = active.get_thread_state_controller();
    let evaluation = evaluate.clone();
    let work = move || {
        let output = evaluation(&mut active);
        (active, output)
    };
    match watchdog::attempt(control, renderer.patience, work) {
        watchdog::Attempt::Finished(engine, output) => {
            renderer.active = Some(Version {
                customized: true,
                engine,
            });
            output
        }
        watchdog::Attempt::Running(supervision) => {
            renderer.suspended = Some(supervision);
            renderer.generation += 1;
            let replacement = original(renderer.extension)?;
            let bundled = renderer.active.insert(replacement);
            evaluate(&mut bundled.engine)
        }
    }
}

fn recover<Output, Evaluate>(renderer: &mut Renderer, evaluate: &Evaluate) -> io::Result<Output>
where
    Output: Send + 'static,
    Evaluate: Fn(&mut Engine) -> io::Result<Output> + Clone + Send + 'static,
{
    match attempt(renderer, evaluate) {
        Ok(value) => return Ok(value),
        Err(error) => reject(renderer, "render", &error),
    }
    if let Some(previous) = renderer.fallback.take() {
        renderer.active = Some(previous);
        renderer.generation += 1;
        match attempt(renderer, evaluate) {
            Ok(value) => return Ok(value),
            Err(error) => tracing::warn!(%error),
        }
    }
    let bundled = original(renderer.extension)?;
    renderer.active = Some(bundled);
    renderer.generation += 1;
    attempt(renderer, evaluate)
}

pub fn text(renderer: &mut Renderer, args: &[&str]) -> String {
    let extension = renderer.extension;
    let owned = args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>();
    let evaluate = move |engine: &mut Engine| {
        let values = owned.iter().map(String::as_str).collect::<Vec<_>>();
        render(extension, engine, &values)
    };
    let outcome = if matches!(extension, Extension::Block) {
        recover(renderer, &block_value)
    } else {
        recover(renderer, &evaluate)
    };
    match outcome {
        Ok(value) => value,
        Err(error) => error.to_string(),
    }
}

fn resolve(policy: &mut Engine, value: &SteelVal) -> io::Result<Provider> {
    let result = policy
        .call_function_by_name_with_args("resolve-model", vec![value.clone()])
        .map_err(io::Error::other)?;
    let SteelVal::StringV(raw) = result else {
        let error = io::Error::other("models.scm: expected resolved preset");
        return Err(error);
    };
    let (spec, source, settings, maximum): (String, String, provider::Settings, Option<String>) =
        serde_json::from_str(&raw)?;
    let mut provider = provider::preset(&spec).map_err(io::Error::other)?;
    provider.effort_source = Some(source);
    provider.settings = settings;
    provider.maximum = maximum;
    provider.preset = value.to_string();
    Ok(provider)
}

fn provider_value(provider: &Provider) -> SteelVal {
    let fields = [
        provider.name.clone(),
        provider.model.clone(),
        provider::thinking_text(&provider.effort).to_owned(),
        provider.preset.clone(),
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
        Some(current) => match presets.iter().find(|item| item.preset == current.preset) {
            Some(preset) => provider_value(preset),
            None => provider_value(current),
        },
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

fn run_model(
    engine: &mut Engine,
    preset: &SteelVal,
    options: &config::Options,
) -> io::Result<Provider> {
    if options.model.is_none() && options.effort.is_none() && options.fast.is_none() {
        return resolve(engine, preset);
    }
    let field = |text: Option<&str>| match text {
        Some(value) => {
            let argument = value.to_owned().into();
            SteelVal::StringV(argument)
        }
        None => SteelVal::BoolV(false),
    };
    let fast = options.fast.map(|value| value.to_string());
    let args = vec![
        preset.clone(),
        field(options.model.as_deref()),
        field(options.effort.as_deref()),
        field(fast.as_deref()),
    ];
    let selected = engine
        .call_function_by_name_with_args("run-model", args)
        .map_err(io::Error::other)?;
    resolve(engine, &selected)
}

fn model_policy(
    mut engine: Engine,
    sources: &[Script],
    options: &config::Options,
    previous: Option<&Provider>,
) -> io::Result<ModelPolicy> {
    load(&mut engine, sources)?;
    if let Some(role) = configured_role(&mut engine, options).map_err(io::Error::other)? {
        let presets = vec![role.provider.clone()];
        let active = role.provider.clone();
        let role = Some(role);
        return Ok(ModelPolicy {
            active,
            engine,
            presets,
            role,
        });
    }
    let Ok(SteelVal::ListV(models)) = engine.extract_value("models") else {
        let error = io::Error::other("config.scm: models must be a nonempty list of presets");
        return Err(error);
    };
    if models.is_empty() {
        let error = io::Error::other("config.scm: models must not be empty");
        return Err(error);
    }
    if let Some(model) = &options.model {
        let value = model.clone().into();
        let preset = SteelVal::StringV(value);
        let active = run_model(&mut engine, &preset, options)?;
        let presets = vec![active.clone()];
        return Ok(ModelPolicy {
            engine,
            presets,
            active,
            role: None,
        });
    }
    let mut presets = Vec::new();
    for value in models.iter() {
        let resolved = resolve(&mut engine, value)?;
        presets.push(resolved);
    }
    let mut active = selected(&mut engine, &presets, previous)?;
    if options.effort.is_some() || options.fast.is_some() {
        let definitions = models.iter();
        let (slot, configured) = presets
            .iter_mut()
            .zip(definitions)
            .find(|(preset, _)| **preset == active)
            .ok_or_else(|| io::Error::other("models.scm: selection must be a configured preset"))?;
        let mut overridden = run_model(&mut engine, configured, options)?;
        overridden.preset = active.preset;
        slot.clone_from(&overridden);
        active = overridden;
    }
    Ok(ModelPolicy {
        engine,
        presets,
        active,
        role: None,
    })
}

pub fn reset_options(settings: &mut Settings) {
    if let Some(base) = settings
        .presets
        .iter()
        .find(|item| item.preset == settings.preset.preset)
    {
        settings.preset.settings.clone_from(&base.settings);
    }
}

fn toggle(options: &mut provider::Settings, data: &SteelVal, action: &str) -> io::Result<String> {
    let SteelVal::StringV(raw) = data else {
        let error = io::Error::other("models.scm: expected a setting toggle");
        return Err(error);
    };
    let [key, value, enabled, disabled]: [String; 4] = serde_json::from_str(raw)?;
    if options.get(&key).is_some_and(|item| item.value == value) {
        options.remove(&key);
        return Ok(disabled);
    }
    let mode = action.to_owned();
    let setting = provider::Setting {
        mode: Some(mode),
        source: "override".to_owned(),
        value,
    };
    options.insert(key, setting);
    Ok(enabled)
}

pub fn select(
    settings: &mut Settings,
    action: &str,
    idle: bool,
) -> io::Result<(bool, Option<String>)> {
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
    let (Some(configured), Some(thinking), change, None) =
        (fields.next(), fields.next(), fields.next(), fields.next())
    else {
        let error = io::Error::other("models.scm: expected preset, thinking and optional toggle");
        return Err(error);
    };
    let mut configured = selection_value(&settings.presets, configured)?;
    if configured.preset == settings.preset.preset {
        configured.settings.clone_from(&settings.preset.settings);
    }
    let notice = match change {
        Some(_) if !idle => {
            let error = io::Error::other("Wait for the current turn to finish");
            return Err(error);
        }
        Some(data) => {
            let notice = toggle(&mut configured.settings, data, action)?;
            Some(notice)
        }
        None => None,
    };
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
    Ok((before != active(settings), notice))
}

pub fn settings() -> io::Result<Settings> {
    let root = crate::config::directory().map_err(io::Error::other)?;
    settings_in(&root)
}

pub fn settings_in(directory: &path::Path) -> io::Result<Settings> {
    let sources = modules::bundled(Extension::Config);
    let engine = Engine::new();
    let defaults = config::Options::default();
    let ModelPolicy {
        engine: mut policy,
        presets,
        role,
        active: preset,
    } = model_policy(engine, &sources, &defaults, None)?;
    let details = details(&mut policy, &preset)?;
    let edit_strategy = selected_strategy(&policy)?;
    let request_retries = selected_retries(&policy)?;
    let response_timeout = selected_timeout(&policy)?;
    let resume_after_limit = selected_resume(&policy)?;
    Ok(Settings {
        details,
        directory: directory.to_owned(),
        edit_strategy,
        request_retries,
        response_timeout,
        resume_after_limit,
        preset,
        role,
        thinking: None,
        presets,
        initialized: false,
        policy,
        error: None,
        observed: if config::options().role.is_some()
            || config::options().model.is_some()
            || config::options().fast.is_some()
            || config::options().effort.is_some()
        {
            Vec::new()
        } else {
            sources.clone()
        },
        working: sources,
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
    let main = settings.role.is_none();
    let thinking = settings.thinking.clone();
    let task = tokio::spawn(async move {
        let candidate = modules::scripts(Extension::Config, &directory).await?;
        if candidate == observed {
            return Ok(None);
        }
        let names = suspects(Extension::Config, &candidate, &working);
        supervised(names, move |engine| {
            let options = config::options();
            let previous = current.as_ref().filter(|_| main);
            let ModelPolicy {
                mut engine,
                presets,
                role,
                active,
            } = model_policy(engine, &candidate, options, previous)?;
            let edit_strategy = selected_strategy(&engine)?;
            let request_retries = selected_retries(&engine)?;
            let response_timeout = selected_timeout(&engine)?;
            let resume_after_limit = selected_resume(&engine)?;
            let previous = previous.filter(|_| role.is_none());
            let details = details(&mut engine, &active)?;
            let thinking = if previous.is_some_and(|item| item.preset == active.preset) {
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
                edit_strategy,
                issue,
                prepared,
                presets,
                request_retries,
                response_timeout,
                resume_after_limit,
                role,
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
            let profile_changed = settings.role.as_ref().map(|named| &named.profile)
                != selection.role.as_ref().map(|named| &named.profile);
            settings.working.clone_from(&selection.prepared.sources);
            settings.observed = selection.prepared.sources;
            settings.edit_strategy = selection.edit_strategy;
            settings.request_retries = selection.request_retries;
            settings.response_timeout = selection.response_timeout;
            settings.resume_after_limit = selection.resume_after_limit;
            settings.details = selection.details;
            settings.error = selection.issue;
            settings.initialized = true;
            settings.policy = selection.prepared.engine;
            settings.role = selection.role;
            settings.preset = selection.active;
            settings.thinking = selection.thinking;
            settings.presets = selection.presets;
            profile_changed || before != active(settings)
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
