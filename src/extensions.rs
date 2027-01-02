use crate::config;
use crate::provider::Provider;
use crate::settings_policy::{self, Choice, ModelChange, Prepared};
use crate::watch::{self, Changes};
use crate::{gleam_session, roles};
use pank_gleam::contracts::config::{McpServer, SelectionAction};
use std::{collections::VecDeque, io, path};

pub struct Layout {
    pub blocks: Vec<crate::capabilities::blocks::Block>,
    pub spacing: crate::theme::Spacing,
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
    task: tokio::task::JoinHandle<io::Result<Option<Prepared>>>,
}

pub enum Opening {
    Deferred(settings_policy::Target),
    Ready(Box<Choice>),
}

pub enum SettingsEvent {
    Failed(io::Error),
    Reloaded,
    Selected {
        previous: Provider,
        notice: Option<String>,
    },
}

struct Selection {
    action: SelectionAction,
    idle: bool,
    label: String,
}

struct PendingSelection {
    revision: watch::Revision,
    steps: VecDeque<Selection>,
    task: tokio::task::JoinHandle<io::Result<ModelChange>>,
}

pub struct Settings {
    action: Option<PendingSelection>,
    changes: Changes,
    conversation: Choice,
    directory: path::PathBuf,
    mcp: tokio::sync::watch::Sender<Vec<McpServer>>,
    pending: Option<Refresh>,
    pending_open: Option<settings_policy::Target>,
    publication: Publication,
    selection: Prepared,
    session: pank_gleam::Session,
}

#[must_use]
pub fn mcp_servers(settings: &Settings) -> tokio::sync::watch::Receiver<Vec<McpServer>> {
    settings.mcp.subscribe()
}

pub async fn load_config(
    session: &pank_gleam::Session,
) -> io::Result<pank_gleam::contracts::config::Settings> {
    settings_policy::load_config(session).await
}

#[must_use]
pub const fn edit_strategy(settings: &Settings) -> crate::edit::Strategy {
    settings.selection.edit_strategy
}

#[must_use]
pub const fn request_retries(settings: &Settings) -> u32 {
    settings.selection.request_retries
}

#[must_use]
pub const fn response_timeout(settings: &Settings) -> Option<std::time::Duration> {
    settings.selection.response_timeout
}

#[must_use]
pub const fn refresh_min_tokens(settings: &Settings) -> u32 {
    settings.selection.refresh_min_tokens
}

#[must_use]
pub const fn reference_min_tokens(settings: &Settings) -> u32 {
    settings.selection.reference_min_tokens
}

#[must_use]
pub const fn resume_after_limit(settings: &Settings) -> bool {
    settings.selection.resume_after_limit
}

#[must_use]
pub fn role(settings: &Settings) -> Option<&roles::Role> {
    settings.selection.role.as_ref()
}

fn accepted(settings: &Settings) -> io::Result<&Prepared> {
    match &settings.publication {
        Publication::Initial => {
            let error = io::Error::other("Wait for the configuration to load");
            Err(error)
        }
        Publication::Unavailable(reason) => {
            let message = reason.clone();
            let error = io::Error::other(message);
            Err(error)
        }
        Publication::Current(_) | Publication::Rejected(_, _) => Ok(&settings.selection),
    }
}

pub fn configured_roles(settings: &mut Settings) -> Result<roles::Roles, roles::Error> {
    let prepared = accepted(settings).map_err(|error| {
        let reason = error.to_string();
        roles::Error::Config(reason)
    })?;
    prepared.roles.clone()
}

pub fn preview_profile(settings: &Settings) -> io::Result<crate::instructions::Profile> {
    let profile = accepted(settings)?.profile.clone();
    Ok(profile)
}

#[must_use]
pub const fn spinner_enabled(settings: &Settings) -> bool {
    settings.selection.spinner
}

pub fn bindings(settings: &Settings) -> io::Result<std::collections::BTreeSet<String>> {
    let keys = accepted(settings)?.bindings.clone();
    Ok(keys)
}

pub fn preview_roles(settings: &mut Settings) -> io::Result<Vec<String>> {
    if role(settings).is_some() {
        let empty = Vec::new();
        return Ok(empty);
    }
    let roles = configured_roles(settings).map_err(io::Error::other)?;
    let names = roles.into_keys().collect();
    Ok(names)
}

pub fn available_models(settings: &mut Settings) -> io::Result<String> {
    let prepared = accepted(settings)?;
    let models = settings_policy::available_models(&prepared.catalog);
    Ok(models)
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
pub fn settled_generation(settings: &Settings) -> Option<Generation> {
    if loading(settings) {
        return None;
    }
    generation(settings)
}

#[must_use]
pub fn active(settings: &Settings) -> Provider {
    let mut provider = settings.conversation.preset.clone();
    provider.revision = settings
        .selection
        .sources
        .providers
        .get(&provider.name)
        .cloned();
    if let Some(level) = &settings.conversation.thinking {
        provider.effort = level.clone();
        provider.effort_source = None;
    }
    provider
}

#[must_use]
pub fn presets(settings: &Settings) -> &[Provider] {
    match generation(settings) {
        Some(_) => &settings.selection.presets,
        None => &[],
    }
}

#[must_use]
pub fn model_details(settings: &Settings) -> &settings_policy::Details {
    &settings.conversation.details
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

pub fn cancel_selection(settings: &mut Settings) {
    if let Some(action) = settings.action.take() {
        action.task.abort();
    }
}

pub fn new_conversation(settings: &mut Settings) {
    cancel_selection(settings);
    settings
        .conversation
        .clone_from(&settings.selection.default);
}

pub fn conversation_choice(
    settings: &Settings,
    request: Option<&crate::requests::Record>,
) -> io::Result<Opening> {
    let target = settings_policy::target(request);
    if generation(settings).is_none() {
        let pending = Opening::Deferred(target);
        return Ok(pending);
    }
    settings_policy::conversation_choice(&settings.selection, &target)
        .map(Box::new)
        .map(Opening::Ready)
}

pub fn open_conversation(settings: &mut Settings, opening: Opening) -> io::Result<()> {
    cancel_selection(settings);
    match opening {
        Opening::Ready(choice) => settings.conversation = *choice,
        Opening::Deferred(target) if generation(settings).is_none() => {
            settings.pending_open = Some(target);
        }
        Opening::Deferred(target) => {
            settings.conversation =
                settings_policy::conversation_choice(&settings.selection, &target)?;
        }
    }
    Ok(())
}

pub fn select(settings: &mut Settings, action: &str, idle: bool) -> io::Result<()> {
    if let Some(reason) = error(settings) {
        let reason = reason.to_owned();
        let error = io::Error::other(reason);
        return Err(error);
    }
    let request = Selection {
        action: settings_policy::parse_action(action)?,
        idle,
        label: format!("models.gleam: select {action}"),
    };
    if let Some(pending) = &mut settings.action {
        if !matches!(
            request.action,
            SelectionAction::CyclePreset
                | SelectionAction::RaiseThinking
                | SelectionAction::LowerThinking
        ) {
            let error = io::Error::other("A model action is already running");
            return Err(error);
        }
        pending.steps.push_back(request);
    } else {
        let revision = *settings.changes.borrow();
        if current_generation(settings).is_none() {
            let error = io::Error::other("Wait for the configuration to load");
            return Err(error);
        }
        let steps = VecDeque::new();
        start_selection(settings, request, revision, steps);
    }
    Ok(())
}

fn start_selection(
    settings: &mut Settings,
    request: Selection,
    revision: watch::Revision,
    steps: VecDeque<Selection>,
) {
    let Selection {
        action: parsed,
        idle,
        label,
    } = request;
    let session = settings.session.clone();
    let sources = settings.selection.sources.clone();
    let directory = settings.directory.clone();
    let presets = settings.selection.presets.clone();
    let catalog = settings.selection.catalog.clone();
    let pinned = settings.conversation.clone();
    let supervised = tokio::spawn(async move {
        let selection = settings_policy::run_selection(
            session, &sources, parsed, presets, catalog, pinned, idle,
        )
        .await
        .map_err(|error| io::Error::other(format!("{label}: {error}")))?;
        let current = settings_policy::read_sources(&directory).await?;
        if current != sources {
            let error =
                io::Error::other("Settings changed during selection. Choose the model again.");
            return Err(error);
        }
        Ok(selection)
    });
    settings.action = Some(PendingSelection {
        revision,
        steps,
        task: supervised,
    });
}

pub async fn settings() -> io::Result<Settings> {
    let root = crate::config::directory().map_err(io::Error::other)?;
    settings_in(&root).await
}

pub async fn settings_in(directory: &path::Path) -> io::Result<Settings> {
    let changes = watch::extensions(directory).map_err(io::Error::other)?;
    connected_settings(directory, changes).await
}

pub async fn connected_settings(directory: &path::Path, changes: Changes) -> io::Result<Settings> {
    let session = gleam_session::current()?;
    let selection = settings_policy::bootstrap(&session).await?;
    let conversation = selection.default.clone();
    let servers = selection.mcp_servers.clone();
    Ok(Settings {
        action: None,
        changes,
        conversation,
        directory: directory.to_owned(),
        mcp: tokio::sync::watch::Sender::new(servers),
        pending: None,
        pending_open: None,
        publication: Publication::Initial,
        selection,
        session,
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
    let working = settings.selection.sources.clone();
    let session = settings.session.clone();
    let initial = generation(settings).is_none();
    let task = tokio::spawn(async move {
        let candidate = settings_policy::read_sources(&directory).await?;
        let options = config::options();
        if candidate == working && !initial {
            return Ok(None);
        }
        settings_policy::evaluate_sources(&session, candidate, options)
            .await
            .map(Some)
    });
    settings.pending = Some(Refresh { revision, task });
}

pub async fn settings_changed(settings: &mut Settings) -> SettingsEvent {
    if let Some(action) = &mut settings.action {
        let revision = action.revision;
        let outcome = (&mut action.task)
            .await
            .map_err(io::Error::other)
            .and_then(std::convert::identity);
        let mut steps = std::mem::take(&mut action.steps);
        settings.action = None;
        if revision != *settings.changes.borrow() || current_generation(settings).is_none() {
            let error =
                io::Error::other("Settings changed during selection. Choose the model again.");
            return SettingsEvent::Failed(error);
        }
        return match outcome {
            Ok(ModelChange { choice, notice }) => {
                let before = active(settings);
                settings.conversation = choice;
                if let Some(next) = steps.pop_front() {
                    start_selection(settings, next, revision, steps);
                }
                SettingsEvent::Selected {
                    previous: before,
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
        let outcome = outcome.and_then(|candidate| {
            if let Some(selection) = &candidate {
                if let Some(target) = &settings.pending_open {
                    settings.conversation =
                        settings_policy::conversation_choice(selection, target)?;
                    settings.pending_open = None;
                } else if generation(settings).is_none() {
                    settings.conversation.clone_from(&selection.default);
                } else {
                    settings_policy::refresh_context(
                        &mut settings.conversation,
                        &selection.catalog,
                    )?;
                }
            }
            Ok(candidate)
        });
        publish(settings, outcome);
        return;
    }
}

fn publish(settings: &mut Settings, outcome: io::Result<Option<Prepared>>) {
    let previous = generation(settings);
    match outcome {
        Ok(candidate) => {
            let id = match previous {
                None => Generation(1),
                Some(id) if candidate.is_none() && error(settings).is_none() => id,
                Some(id) => Generation(id.0 + 1),
            };
            if let Some(selection) = candidate {
                if selection.mcp_servers != settings.selection.mcp_servers {
                    let servers = selection.mcp_servers.clone();
                    settings.mcp.send_replace(servers);
                }
                settings.selection = selection;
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
