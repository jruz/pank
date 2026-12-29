use crate::{
    config, extensions, hook_activity, live, measurements,
    modules::{self, Extension},
    provider, transcript, ui,
};
use pank_gleam::{self as gleam, contracts::status, domain};
use std::{io, path, time::SystemTime};

pub type View = live::View<status::Status, domain::Rows>;

fn window(value: &crate::chat::Window) -> status::Window {
    let minutes = value.reset_at.and_then(|reset| {
        let now = match SystemTime::now().duration_since(SystemTime::UNIX_EPOCH) {
            Ok(now) => now.as_secs(),
            Err(error) => {
                tracing::warn!(%error);
                return None;
            }
        };
        let minutes = reset.saturating_sub(now).div_ceil(60);
        match i64::try_from(minutes) {
            Ok(count) => Some(count),
            Err(error) => {
                tracing::warn!(%error);
                None
            }
        }
    });
    status::Window {
        used: value.used_percent,
        minutes,
    }
}

fn plan(model: &ui::Model) -> Option<status::Plan> {
    let value = model.facts.get("plan")?;
    Some(status::Plan {
        state: value.get("state")?.as_str()?.to_owned(),
        completed: value.get("completed").and_then(serde_json::Value::as_i64),
        total: value.get("total").and_then(serde_json::Value::as_i64),
    })
}

fn account(model: &ui::Model, provider: &provider::Provider) -> Option<String> {
    let value = model.published.get("account")?;
    if value.get("provider")?.as_str()? != provider.name {
        return None;
    }
    let active = value.get("active")?.as_str()?.to_owned();
    Some(active)
}

fn snapshot(
    model: &ui::Model,
    settings: &extensions::Settings,
    provider: &provider::Provider,
    width: u16,
) -> Result<status::Status, io::Error> {
    let details = extensions::model_details(settings);
    let (short, long) = measurements::windows(&model.measurements, provider);
    let published = &model.published;
    let unread = published
        .get("messenger")
        .and_then(|status| status.get("unread"))
        .and_then(serde_json::Value::as_i64);
    let watches = published
        .get("woodpecker")
        .and_then(|status| status.get("watches"))
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .map(|watch| {
            watch
                .get("problem")
                .is_some_and(|problem| !problem.is_null())
        })
        .collect();
    let name = provider.name.clone();
    let model_id = provider.model.clone();
    let facts = domain::Facts {
        provider: domain::provider(name).map_err(io::Error::other)?,
        model: domain::model(model_id).map_err(io::Error::other)?,
        width: domain::columns(width).map_err(io::Error::other)?,
    };
    Ok(status::Status {
        facts,
        label: details.label.clone(),
        effort: provider::thinking_text(&provider.effort).to_owned(),
        modes: provider
            .settings
            .values()
            .filter_map(|setting| setting.mode.clone())
            .collect(),
        context: details.context,
        usage: measurements::usage(&model.measurements, provider),
        short: short.map(window),
        long: long.map(window),
        state: measurements::state(&model.measurements).to_owned(),
        phase: ui::phase(model).to_owned(),
        path: model.path.clone(),
        has_input: model
            .transcript
            .rows
            .iter()
            .any(|row| matches!(row, transcript::Row::User(..))),
        processes: i64::try_from(model.processes).map_err(io::Error::other)?,
        worker_jobs: i64::try_from(model.worker_jobs).map_err(io::Error::other)?,
        agents: i64::try_from(model.agents).map_err(io::Error::other)?,
        hook: model.hook.map(hook_activity::fact),
        account: account(model, provider),
        unread,
        watches,
        plan: plan(model),
    })
}

pub fn start(directory: &path::Path, session: &gleam::Session) -> io::Result<View> {
    let bundled = modules::source(Extension::Statusline);
    let source = match config::statusline() {
        Some(path) => {
            let file = path.to_owned();
            live::Source::Selected(file)
        }
        None if config::discover() => {
            let name = modules::file(Extension::Statusline);
            let path = directory.join(name);
            live::Source::Discovered(path, bundled)
        }
        None => live::Source::Bundled(bundled),
    };
    live::start(session, source, &status::VIEW)
}

pub fn update(
    view: &View,
    model: &ui::Model,
    settings: &extensions::Settings,
    provider: &provider::Provider,
    width: u16,
) -> io::Result<()> {
    if width > 0 && extensions::generation(settings).is_some() {
        let facts = snapshot(model, settings, provider, width)?;
        live::update(view, facts);
    }
    Ok(())
}
