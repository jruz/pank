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
    engine: Engine,
    sources: Vec<Script>,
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
    reload: Reload,
    suspended: Option<watchdog::Supervision<Version>>,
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

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Generation(usize);

enum Publication {
    Current(Generation),
    Initial,
    Rejected(Generation, String),
    Unavailable(String),
}

struct Refresh {
    revision: watch::Revision,
    task: tokio::task::JoinHandle<io::Result<Option<Selection>>>,
}

#[derive(Clone)]
struct Choice {
    allowed: AllowedSettings,
    details: Details,
    preset: Provider,
    thinking: Option<provider::ThinkingLevel>,
}

#[derive(Clone)]
pub struct Details {
    pub cache_seconds: Option<u32>,
    pub context: Option<u32>,
    pub label: String,
}

#[derive(Clone)]
struct AllowedSettings(std::collections::HashMap<String, Vec<String>>);

struct ModelChange {
    choice: Choice,
    notice: Option<String>,
}

pub enum SettingsEvent {
    Failed(io::Error),
    Reloaded,
    Selected {
        changed: bool,
        notice: Option<String>,
    },
}

pub struct Settings {
    action: Option<tokio::task::JoinHandle<io::Result<ModelChange>>>,
    changes: Changes,
    conversation: Choice,
    directory: path::PathBuf,
    pending: Option<Refresh>,
    publication: Publication,
    selection: Selection,
}

struct ModelPolicy {
    active: Provider,
    engine: Engine,
    presets: Vec<Provider>,
    role: Option<roles::Role>,
}

struct Selection {
    default: Choice,
    edit_strategy: crate::edit::Strategy,
    prepared: Version,
    presets: Vec<Provider>,
    profile: crate::instructions::Profile,
    request_retries: u32,
    response_timeout: Option<std::time::Duration>,
    resume_after_limit: bool,
    role: Option<roles::Role>,
    spinner: bool,
}

enum Reload {
    Idle(Option<watch::Revision>),
    Preparing {
        revision: watch::Revision,
        task: tokio::task::JoinHandle<Change>,
    },
}

enum Change {
    Accepted(Box<Version>),
    Rejected(Vec<Script>, io::Error),
    Unchanged,
    Unreadable(String),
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
    settings.selection.edit_strategy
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
    settings.selection.request_retries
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
    settings.selection.response_timeout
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
    settings.selection.resume_after_limit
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
    settings.selection.role.as_ref()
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

pub fn configured_roles(settings: &mut Settings) -> Result<roles::Roles, roles::Error> {
    declared_roles(&mut settings.selection.prepared.engine, None)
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
    let profile = settings.selection.profile.clone();
    Ok(profile)
}

#[must_use]
pub const fn spinner_enabled(settings: &Settings) -> bool {
    settings.selection.spinner
}

pub fn bindings(settings: &Settings) -> io::Result<std::collections::BTreeSet<String>> {
    let mut keys = std::collections::BTreeSet::new();
    for script in &settings.selection.prepared.sources {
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
    let roles =
        declared_roles(&mut settings.selection.prepared.engine, None).map_err(io::Error::other)?;
    let names = roles.into_keys().collect();
    Ok(names)
}

pub fn available_models(settings: &mut Settings) -> io::Result<String> {
    let args = Vec::new();
    let result = settings
        .selection
        .prepared
        .engine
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

pub async fn initialize(config: &mut Renderer) -> io::Result<()> {
    start_trial(config, &[]);
    loop {
        let result = evaluated(&mut config.reload).await;
        if finish_trial(config, result) {
            break;
        }
        start_trial(config, &[]);
    }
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
        .active
        .as_ref()
        .is_none_or(|version| !modules::customized(&version.sources));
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
pub fn current_generation(settings: &Settings) -> Option<Generation> {
    match settings.publication {
        Publication::Current(id) if !loading(settings) => Some(id),
        Publication::Current(_)
        | Publication::Initial
        | Publication::Rejected(..)
        | Publication::Unavailable(_) => None,
    }
}

#[must_use]
pub fn active(settings: &Settings) -> Provider {
    let mut provider = settings.conversation.preset.clone();
    if let Some(level) = &settings.conversation.thinking {
        provider.effort = level.clone();
        provider.effort_source = None;
    }
    provider
}

#[must_use]
pub fn presets(settings: &Settings) -> &[Provider] {
    &settings.selection.presets
}

#[must_use]
pub fn model_details(settings: &Settings) -> &Details {
    &settings.conversation.details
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
    match &settings.publication {
        Publication::Unavailable(reason) | Publication::Rejected(_, reason) => Some(reason),
        Publication::Initial | Publication::Current(_) => None,
    }
}

#[must_use]
pub const fn generation(settings: &Settings) -> Option<Generation> {
    match settings.publication {
        Publication::Initial | Publication::Unavailable(_) => None,
        Publication::Current(id) | Publication::Rejected(id, _) => Some(id),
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

fn spinner(engine: &Engine) -> io::Result<bool> {
    read_profile(engine)?;
    selected_retries(engine)?;
    selected_resume(engine)?;
    let Ok(SteelVal::BoolV(enabled)) = engine.extract_value("spinner") else {
        let error = io::Error::other("config.scm: expected boolean spinner");
        return Err(error);
    };
    Ok(enabled)
}

fn render(extension: Extension, engine: &mut Engine, args: &[&str]) -> io::Result<String> {
    let (function, args) = match extension {
        Extension::Config => return spinner(engine).map(|enabled| enabled.to_string()),
        Extension::Accounts
        | Extension::Activityline
        | Extension::Adapter
        | Extension::Agent
        | Extension::Agy
        | Extension::Claude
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
        | Extension::Claude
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

async fn observe(
    extension: Extension,
    directory: &path::Path,
    path: &path::Path,
) -> Result<Vec<Script>, String> {
    if !matches!(extension, Extension::Block) {
        return modules::scripts(extension, directory)
            .await
            .map_err(|error| source_failure(path, &error));
    }
    let Some(name) = path.file_name().and_then(std::ffi::OsStr::to_str) else {
        let file = path.display();
        return Err(format!("Invalid renderer name: {file}"));
    };
    match config::source(path, name).await {
        Ok(scripts) if scripts.is_empty() => {
            let file = path.display();
            Err(format!("Missing renderer: {file}"))
        }
        Ok(scripts) => Ok(scripts),
        Err(error) => {
            let reason = source_failure(path, &error);
            Err(reason)
        }
    }
}

fn accept(renderer: &mut Renderer, candidate: Version) {
    renderer.fallback = renderer.active.replace(candidate);
    renderer.generation += 1;
    renderer.failure = None;
    renderer.patience = PATIENCE;
    renderer.suspended = None;
}

fn reject(renderer: &mut Renderer, phase: &str, error: &io::Error) {
    let name = modules::file(renderer.extension);
    diagnostics::extension(name, phase, "extension rejected");
    let reason = error.to_string();
    renderer.failure = Some(reason);
}

fn resume(renderer: &mut Renderer, outcome: Result<Version, watchdog::Error>) {
    renderer.suspended = None;
    renderer.generation += 1;
    match outcome {
        Ok(version) => {
            renderer.patience *= 2;
            renderer.active = Some(version);
        }
        Err(error) => {
            if renderer.failure.is_none() {
                let file = modules::file(renderer.extension);
                let failure = io::Error::other(format!("{file}: {error}"));
                reject(renderer, "render", &failure);
            }
            if let Some(previous) = renderer.fallback.take() {
                renderer.active = Some(previous);
            }
        }
    }
}

async fn resumed(
    suspended: Option<&mut watchdog::Supervision<Version>>,
) -> Result<Version, watchdog::Error> {
    match suspended {
        Some(supervision) => watchdog::settled(supervision).await,
        None => std::future::pending().await,
    }
}

fn start_trial(renderer: &mut Renderer, args: &[&str]) {
    if let Reload::Preparing { task, .. } = &renderer.reload {
        task.abort();
    }
    let revision = *renderer.changes.borrow_and_update();
    let directory = renderer.directory.clone();
    let path = renderer.path.clone();
    let extension = renderer.extension;
    let previous = renderer.observed.clone();
    let working = renderer
        .active
        .as_ref()
        .map(|version| version.sources.clone());
    let arguments = args.iter().map(|arg| (*arg).to_owned()).collect();
    let task = tokio::spawn(async move {
        let observed = observe(extension, &directory, &path).await;
        if observed == previous {
            return Change::Unchanged;
        }
        let sources = match observed {
            Ok(value) => value,
            Err(reason) => return Change::Unreadable(reason),
        };
        let base = match working {
            Some(prior) => prior,
            None => modules::bundled(extension),
        };
        let scripts = sources.clone();
        match trial(extension, scripts, base, arguments).await {
            Ok(candidate) => {
                let ready = Box::new(candidate);
                Change::Accepted(ready)
            }
            Err(error) => Change::Rejected(sources, error),
        }
    });
    renderer.reload = Reload::Preparing { revision, task };
}

async fn evaluated(reload: &mut Reload) -> Result<Change, tokio::task::JoinError> {
    match reload {
        Reload::Preparing { task, .. } => task.await,
        Reload::Idle(_) => std::future::pending().await,
    }
}

fn finish_trial(renderer: &mut Renderer, result: Result<Change, tokio::task::JoinError>) -> bool {
    let Reload::Preparing { revision, .. } = renderer.reload else {
        return false;
    };
    let seen = Some(revision);
    renderer.reload = Reload::Idle(seen);
    if revision != *renderer.changes.borrow() {
        return false;
    }
    match result {
        Ok(Change::Unchanged) => {}
        Ok(Change::Accepted(candidate)) => {
            let sources = candidate.sources.clone();
            renderer.observed = Ok(sources);
            accept(renderer, *candidate);
        }
        Ok(Change::Unreadable(reason)) => {
            let description = reason.clone();
            renderer.observed = Err(description);
            renderer.failure = Some(reason);
        }
        Ok(Change::Rejected(sources, error)) => {
            renderer.observed = Ok(sources);
            reject(renderer, "reload", &error);
        }
        Err(error) => {
            let failure = io::Error::other(error);
            reject(renderer, "reload", &failure);
        }
    }
    true
}

pub async fn changed(renderer: &mut Renderer, args: &[&str]) {
    loop {
        let seen = match renderer.reload {
            Reload::Idle(previous) => previous,
            Reload::Preparing { revision, .. } => Some(revision),
        };
        tokio::select! {
            biased;
            _revision = watch::after(&mut renderer.changes, seen) => start_trial(renderer, args),
            result = evaluated(&mut renderer.reload) => {
                if finish_trial(renderer, result) {return;}
            }
            outcome = resumed(renderer.suspended.as_mut()) => {
                resume(renderer, outcome);
                return;
            }
        }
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
) -> io::Result<Renderer> {
    let mut renderer = bundled(directory, extension, changes).await?;
    if let Err(error) = initialize(&mut renderer).await {
        tracing::debug!(%error, "Using bundled renderer");
    }
    Ok(renderer)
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
) -> io::Result<Version> {
    let names = suspects(extension, &scripts, &working);
    supervised(names, move |mut engine| {
        load(&mut engine, &scripts)?;
        let values = args.iter().map(String::as_str).collect::<Vec<_>>();
        probe(extension, &mut engine, &values)?;
        Ok(Version {
            engine,
            sources: scripts,
        })
    })
    .await
}

fn connected_sources(
    directory: &path::Path,
    extension: Extension,
    changes: &Changes,
    scripts: Vec<Script>,
    active: Option<Engine>,
) -> io::Result<Renderer> {
    let active = active.map(|engine| Version {
        engine,
        sources: scripts.clone(),
    });
    Ok(Renderer {
        active,
        changes: changes.clone(),
        directory: directory.to_owned(),
        extension,
        failure: None,
        fallback: None,
        generation: 0,
        observed: Ok(scripts),
        path: modules::location(extension, directory)?,
        patience: PATIENCE,
        reload: Reload::Idle(None),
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
        engine,
        sources: scripts,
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
    if !modules::customized(&version.sources) {
        let bundled = renderer.active.insert(version);
        return evaluate(&mut bundled.engine);
    }
    let mut active = version;
    let control = active.engine.get_thread_state_controller();
    let evaluation = evaluate.clone();
    let work = move || {
        let output = evaluation(&mut active.engine);
        (active, output)
    };
    match watchdog::attempt(control, renderer.patience, work) {
        watchdog::Attempt::Finished(finished, output) => {
            renderer.active = Some(finished);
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
    allowed_settings(policy, &provider)?;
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

fn selected(policy: &mut Engine, presets: &[Provider]) -> io::Result<Provider> {
    let args = vec![
        preset_values(presets),
        SteelVal::BoolV(false),
        SteelVal::BoolV(false),
    ];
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
    let mut active = selected(&mut engine, &presets)?;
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

pub fn new_conversation(settings: &mut Settings) {
    if let Some(action) = settings.action.take() {
        action.abort();
    }
    settings
        .conversation
        .clone_from(&settings.selection.default);
}

fn allowed_settings(engine: &mut Engine, preset: &Provider) -> io::Result<AllowedSettings> {
    let args = strings(&[&preset.name, &preset.model]);
    let declared = engine
        .call_function_by_name_with_args("allowed-settings", args)
        .map_err(io::Error::other)?;
    let values = steel::rvals::FromSteelVal::from_steelval(&declared).map_err(io::Error::other)?;
    let allowed = AllowedSettings(values);
    for (name, setting) in &preset.settings {
        require_setting(&allowed, preset, name, &setting.value)?;
    }
    Ok(allowed)
}

fn require_setting(
    allowed: &AllowedSettings,
    preset: &Provider,
    key: &str,
    value: &str,
) -> io::Result<()> {
    if allowed
        .0
        .get(key)
        .is_some_and(|values| values.iter().any(|item| item == value))
    {
        Ok(())
    } else {
        let reason = format!("invalid {key} {value} for {}/{}", preset.name, preset.model);
        let error = io::Error::other(reason);
        Err(error)
    }
}

fn toggle(choice: &mut Choice, data: &SteelVal, action: &str) -> io::Result<String> {
    let SteelVal::StringV(raw) = data else {
        let error = io::Error::other("models.scm: expected a setting toggle");
        return Err(error);
    };
    let [key, value, enabled, disabled]: [String; 4] = serde_json::from_str(raw)?;
    require_setting(&choice.allowed, &choice.preset, &key, &value)?;
    let options = &mut choice.preset.settings;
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

pub fn select(settings: &mut Settings, action: &str, idle: bool) -> io::Result<()> {
    if let Some(reason) = error(settings) {
        let reason = reason.to_owned();
        let error = io::Error::other(reason);
        return Err(error);
    }
    if generation(settings).is_none() {
        let error = io::Error::other("Wait for the configuration to load");
        return Err(error);
    }
    if settings.action.is_some() {
        let error = io::Error::other("A model action is already running");
        return Err(error);
    }
    let mut engine = settings.selection.prepared.engine.clone();
    let control = engine.get_thread_state_controller();
    let presets = settings.selection.presets.clone();
    let pinned = settings.conversation.clone();
    let name = action.to_owned();
    let label = format!("models.scm: apply-model-action {action}");
    let supervised = tokio::spawn(async move {
        let task = watchdog::run(control, move || {
            apply_model_action(&mut engine, &presets, pinned, &name, idle)
        });
        task.await
            .map_err(io::Error::other)
            .and_then(std::convert::identity)
            .map_err(|error| io::Error::other(format!("{label}: {error}")))
    });
    settings.action = Some(supervised);
    Ok(())
}

fn apply_model_action(
    engine: &mut Engine,
    presets: &[Provider],
    pinned: Choice,
    action: &str,
    idle: bool,
) -> io::Result<ModelChange> {
    let override_value = match &pinned.thinking {
        Some(level) => {
            let text = provider::thinking_text(level).into();
            SteelVal::StringV(text)
        }
        None => SteelVal::BoolV(false),
    };
    let args = vec![
        SteelVal::StringV(action.into()),
        preset_values(presets),
        provider_value(&pinned.preset),
        override_value,
    ];
    let value = engine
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
    let mut choice = if provider_value(&pinned.preset) == *configured {
        pinned
    } else {
        let preset = selection_value(presets, configured)?;
        model_choice(engine, preset)?
    };
    let notice = match change {
        Some(_) if !idle => {
            let error = io::Error::other("Wait for the current turn to finish");
            return Err(error);
        }
        Some(data) => {
            let notice = toggle(&mut choice, data, action)?;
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
        validate_level(engine, &choice.preset, &level)?;
        Some(level)
    };
    choice.thinking = thinking;
    Ok(ModelChange { choice, notice })
}

fn model_choice(engine: &mut Engine, preset: Provider) -> io::Result<Choice> {
    Ok(Choice {
        allowed: allowed_settings(engine, &preset)?,
        details: details(engine, &preset)?,
        preset,
        thinking: None,
    })
}

pub fn settings() -> io::Result<Settings> {
    let root = crate::config::directory().map_err(io::Error::other)?;
    settings_in(&root)
}

pub fn settings_in(directory: &path::Path) -> io::Result<Settings> {
    let changes = watch::extensions(directory).map_err(io::Error::other)?;
    connected_settings(directory, changes)
}

pub fn connected_settings(directory: &path::Path, changes: Changes) -> io::Result<Settings> {
    let sources = modules::bundled(Extension::Config);
    let engine = Engine::new();
    let defaults = config::Options::default();
    let selection = prepare_settings(engine, sources, &defaults)?;
    let conversation = selection.default.clone();
    Ok(Settings {
        action: None,
        changes,
        conversation,
        directory: directory.to_owned(),
        pending: None,
        publication: Publication::Initial,
        selection,
    })
}

fn prepare_settings(
    engine: Engine,
    sources: Vec<Script>,
    options: &config::Options,
) -> io::Result<Selection> {
    let ModelPolicy {
        mut engine,
        presets,
        role,
        active: preset,
    } = model_policy(engine, &sources, options)?;
    let default = model_choice(&mut engine, preset)?;
    let base = match &role {
        Some(named) => named.profile.clone(),
        None => read_profile(&engine)?,
    };
    let profile = run_profile(base)?;
    Ok(Selection {
        default,
        edit_strategy: selected_strategy(&engine)?,
        profile,
        request_retries: selected_retries(&engine)?,
        response_timeout: selected_timeout(&engine)?,
        resume_after_limit: selected_resume(&engine)?,
        spinner: spinner(&engine)?,
        prepared: Version { engine, sources },
        presets,
        role,
    })
}

#[must_use]
pub fn loading(settings: &Settings) -> bool {
    settings.action.is_some()
        || settings.pending.is_some()
        || matches!(settings.changes.has_changed(), Ok(true))
}

pub fn start_refresh(settings: &mut Settings) {
    let revision = *settings.changes.borrow_and_update();
    if let Some(previous) = settings.pending.take() {
        previous.task.abort();
    }
    let directory = settings.directory.clone();
    let working = settings.selection.prepared.sources.clone();
    let initial = generation(settings).is_none();
    let task = tokio::spawn(async move {
        let candidate = modules::scripts(Extension::Config, &directory).await?;
        let options = config::options();
        let overrides = options.role.is_some()
            || options.model.is_some()
            || options.fast.is_some()
            || options.effort.is_some();
        if candidate == working && !(initial && overrides) {
            return Ok(None);
        }
        let names = suspects(Extension::Config, &candidate, &working);
        supervised(names, move |engine| {
            prepare_settings(engine, candidate, options).map(Some)
        })
        .await
    });
    settings.pending = Some(Refresh { revision, task });
}

pub async fn settings_changed(settings: &mut Settings) -> SettingsEvent {
    if let Some(action) = &mut settings.action {
        let outcome = action
            .await
            .map_err(io::Error::other)
            .and_then(std::convert::identity);
        settings.action = None;
        return match outcome {
            Ok(ModelChange { choice, notice }) => {
                let before = active(settings);
                settings.conversation = choice;
                SettingsEvent::Selected {
                    changed: before != active(settings),
                    notice,
                }
            }
            Err(error) => SettingsEvent::Failed(error),
        };
    }
    if settings.pending.is_none() {
        watch::changed(&mut settings.changes).await;
    }
    refresh(settings).await;
    SettingsEvent::Reloaded
}

pub async fn refresh(settings: &mut Settings) {
    if settings.pending.is_none() {
        start_refresh(settings);
    }
    while let Some(pending) = &mut settings.pending {
        let result = tokio::select! {
            biased;
            () = watch::changed(&mut settings.changes) => {
                start_refresh(settings);
                continue;
            }
            result = &mut pending.task => result,
        };
        if pending.revision != *settings.changes.borrow() {
            start_refresh(settings);
            continue;
        }
        settings.pending = None;
        let outcome = result
            .map_err(io::Error::other)
            .and_then(std::convert::identity);
        publish(settings, outcome);
        return;
    }
}

fn publish(settings: &mut Settings, outcome: io::Result<Option<Selection>>) {
    let previous = generation(settings);
    match outcome {
        Ok(candidate) => {
            let id = match previous {
                None => Generation(1),
                Some(id) if candidate.is_none() && error(settings).is_none() => id,
                Some(id) => Generation(id.0 + 1),
            };
            if let Some(selection) = candidate {
                settings.selection = selection;
            }
            if previous.is_none() {
                new_conversation(settings);
            }
            settings.publication = Publication::Current(id);
        }
        Err(error) => {
            let reason = error.to_string();
            settings.publication = match previous {
                Some(id) => Publication::Rejected(id, reason),
                None => Publication::Unavailable(reason),
            };
        }
    }
}
