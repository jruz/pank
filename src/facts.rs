use crate::{delay, extensions, live, pause, provider, retry, tool_log, ui, watch};
use pank_gleam::contracts::sources::{self, File, State};
use serde_json::Value;
use std::{collections::BTreeMap, io, path, time};

pub struct Subscription {
    inputs: BTreeMap<String, String>,
    updates: watch::Changes,
    view: live::View<Vec<File>, Option<sources::Publication>>,
}
pub fn clock() -> Option<u64> {
    match time::SystemTime::now().duration_since(time::UNIX_EPOCH) {
        Ok(now) => {
            let seconds = now.as_secs();
            Some(seconds)
        }
        Err(error) => {
            tracing::warn!(%error);
            None
        }
    }
}
pub fn snapshot(
    model: &ui::Model,
    provider: &provider::Provider,
    settings: &extensions::Settings,
    dimensions: Option<ratatui::layout::Size>,
) -> Value {
    let terminal =
        dimensions.map(|area| serde_json::json!({"width":area.width,"height":area.height}));
    let details = extensions::model_details(settings);
    let presets: Vec<_> = extensions::presets(settings)
        .iter()
        .map(|preset| {
            serde_json::json!({"provider":preset.name,"name":preset.model,
            "effort":provider::thinking_text(&preset.effort),"effort-source":preset.effort_source})
        })
        .collect();
    let active_modes: Vec<_> = provider
        .settings
        .values()
        .filter_map(|setting| setting.mode.as_deref())
        .collect();
    let pauses = ui::delays(model)
        .filter_map(|(agent, waiting)| delay::pause(waiting).map(|pause| pause::fact(agent, pause)))
        .collect::<Vec<_>>();
    let retries = ui::delays(model)
        .filter_map(|(agent, waiting)| delay::retry(waiting).map(|retry| retry::fact(agent, retry)))
        .collect::<Vec<_>>();
    let data = &model.measurements;
    let clock = clock();
    let (short, long) = crate::measurements::windows(data, provider, clock);
    serde_json::json!({
        "account":crate::measurements::account(&model.published,provider),
        "usage":crate::measurements::steel_usage(data,provider),
        "limits":{"short":short,"long":long},
        "terminal": terminal,
        "status": crate::measurements::state(data),
        "model": {"name":provider.model,"effort":crate::provider::thinking_text(&provider.effort),
            "effort-source":provider.effort_source,"settings":provider.settings,"maximum":provider.maximum,
            "modes":active_modes,"context":details.context,"cache-seconds":details.cache_seconds},
        "presets":presets,
        "provider":provider.name,
        "provider-label":details.label,
        "published":model.published,
        "session":{
            "id":model.session,
            "has-user-input":model.transcript.rows.iter().any(|row| matches!(row,crate::transcript::Row::User(..))),
            "reasoning":model.transcript.reasoning,
            "frame":model.spinner_enabled.then_some(model.spinner),
            "state":ui::phase(model),
            "path":model.path
        },
        "measurements":crate::measurements::snapshot(data),
        "pauses":pauses,
        "retries":retries,
        "time":clock,
        "main":{"jobs":model.processes,"tools":tool_log::running(&model.transcript.tools.log)},
        "workers":{"active":model.agents,"jobs":model.worker_jobs,"tools":model.worker_tools},
        "hook-status":model.hook,
        "extensions":model.facts
    })
}

pub fn subscribe(session: &pank_gleam::Session, source: live::Source) -> io::Result<Subscription> {
    let view = live::start(session, source, &sources::VIEW)?;
    let empty = Vec::new();
    live::update(&view, empty);
    let updates = watch::files(&[]).map_err(io::Error::other)?;
    Ok(Subscription {
        view,
        inputs: BTreeMap::new(),
        updates,
    })
}

pub fn error(subscription: &Subscription) -> Option<String> {
    live::error(&subscription.view, "Facts")
}

async fn read(path: &path::Path) -> State {
    match crate::local_text::read(path).await {
        Ok(body) => State::Ready(body),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            tracing::trace!(%error);
            State::Missing
        }
        Err(error) => {
            tracing::warn!(%error);
            State::Invalid
        }
    }
}
async fn refresh(subscription: &Subscription) {
    let mut files = Vec::new();
    for (name, path) in &subscription.inputs {
        let location = path.as_ref();
        let state = read(location).await;
        files.push(File {
            name: name.clone(),
            path: path.clone(),
            state,
        });
    }
    live::update(&subscription.view, files);
}
pub async fn changed(
    subscription: &mut Subscription,
    listeners: &mut crate::listeners::registry::View,
) -> io::Result<Option<ui::CustomFacts>> {
    let mut updates = subscription.updates.clone();
    tokio::select! {
        () = crate::listeners::registry::changed(listeners) => return Ok(None),
        result = live::changed(&mut subscription.view) => result?,
        () = watch::changed(&mut updates) => {
            refresh(subscription).await;
            subscription.updates=updates;
            return Ok(None);
        }
    }
    let Some(publication) = live::value(&subscription.view) else {
        return Ok(None);
    };
    if publication.sources != subscription.inputs {
        let paths = publication
            .sources
            .values()
            .map(path::PathBuf::from)
            .collect::<Vec<_>>();
        subscription.updates = watch::files(&paths).map_err(io::Error::other)?;
        subscription.inputs = publication.sources;
        if !subscription.inputs.is_empty() {
            return Ok(None);
        }
    }
    let values = Some(publication.values);
    Ok(values)
}
