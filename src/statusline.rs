use crate::{
    config, extensions, hook_activity, measurements,
    modules::{self, Extension},
    provider, shell, transcript, ui, watch,
};
use pank_gleam::{self as gleam, domain, host};
use std::{io, path, time::SystemTime};
use tokio::sync::watch as channel;

#[derive(Debug, thiserror::Error)]
enum Error {
    #[error(transparent)]
    Source(#[from] io::Error),
    #[error(transparent)]
    View(#[from] gleam::Error),
}

#[derive(Default)]
struct Frame {
    error: Option<String>,
    rejection: Option<String>,
    rows: domain::Rows,
}

pub struct View {
    input: channel::Sender<Option<domain::Status>>,
    output: channel::Receiver<Frame>,
}

struct Working(host::Statusline);

fn window(value: &crate::chat::Window) -> domain::Window {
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
    domain::Window {
        used: value.used_percent,
        minutes,
    }
}

fn plan(model: &ui::Model) -> Option<domain::Plan> {
    let value = model.facts.get("plan")?;
    Some(domain::Plan {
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
) -> Result<domain::Status, domain::Error> {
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
        provider: domain::provider(name)?,
        model: domain::model(model_id)?,
        width: domain::columns(width)?,
    };
    Ok(domain::Status {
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
        processes: model.processes,
        worker_jobs: model.worker_jobs,
        agents: model.agents,
        hook: model.hook.map(hook_activity::fact),
        account: account(model, provider),
        unread,
        watches,
        plan: plan(model),
    })
}

fn launch(command: &mut tokio::process::Command) -> io::Result<tokio::process::Child> {
    command.arg0("pank-gleam");
    shell::spawn(command)
}

async fn compile(
    session: &mut gleam::Session,
    file: Option<&path::Path>,
) -> Result<host::Statusline, Error> {
    let source = match file {
        Some(path) if config::statusline().is_some() => {
            let source = tokio::fs::read_to_string(path).await?;
            Some(source)
        }
        Some(path) => config::optional(path).await?,
        None => None,
    };
    let source = match source.as_deref() {
        Some(local) => local,
        None => modules::source(Extension::Statusline),
    };
    let view = host::statusline(session, source).await?;
    Ok(view)
}

async fn probe(
    session: &mut gleam::Session,
    file: Option<&path::Path>,
    input: &mut channel::Receiver<Option<domain::Status>>,
) -> Result<(Working, domain::Rows), Error> {
    let mut candidate = compile(session, file).await?;
    loop {
        let data = input
            .borrow_and_update()
            .clone()
            .ok_or(gleam::Error::Stopped)?;
        let rows = host::rows(&mut candidate, data).await?;
        if !input.has_changed().is_ok_and(|changed| changed) {
            return Ok((Working(candidate), rows));
        }
    }
}

async fn follow(
    mut session: gleam::Session,
    file: Option<path::PathBuf>,
    mut edits: watch::Changes,
    mut input: channel::Receiver<Option<domain::Status>>,
    output: channel::Sender<Frame>,
) {
    let mut view: Option<Working> = None;
    if let Err(_closed) = input.wait_for(Option::is_some).await {
        return;
    }
    loop {
        tokio::select! {
            biased;
            () = output.closed() => return,
            () = watch::changed(&mut edits) => {
                let result = probe(&mut session, file.as_deref(), &mut input).await;
                if edits.has_changed().is_ok_and(|changed| changed) {
                    continue;
                }
                match result {
                    Ok((working, rows)) => {
                        view = Some(working);
                        output.send_replace(Frame { rows, rejection: None, error: None });
                        continue;
                    }
                    Err(error) => {
                        let reason = error.to_string();
                        output.send_modify(|frame| frame.rejection = Some(reason));
                    }
                }
            },
            change = input.changed() => if change.is_err() {return;},
        }
        let Some(Working(active)) = view.as_mut() else {
            continue;
        };
        let Some(data) = input.borrow_and_update().clone() else {
            continue;
        };
        let render = host::rows(active, data).await;
        output.send_modify(|frame| match render {
            Ok(rows) => {
                frame.rows = rows;
                frame.error = None;
            }
            Err(error) => {
                let cause = error.to_string();
                frame.error = Some(cause);
            }
        });
    }
}

pub fn start(directory: &path::Path, worker: &path::Path) -> io::Result<View> {
    let session = gleam::session(worker, launch);
    let name = modules::file(Extension::Statusline);
    let file = config::statusline()
        .map(path::Path::to_path_buf)
        .or_else(|| config::discover().then(|| directory.join(name)));
    let paths = file.as_slice();
    let edits = watch::files(paths).map_err(io::Error::other)?;
    let (input, requests) = channel::channel(None);
    let initial = Frame::default();
    let (frames, output) = channel::channel(initial);
    let task = follow(session, file, edits, requests, frames);
    tokio::spawn(task);
    Ok(View { input, output })
}

pub fn update(
    view: &View,
    model: &ui::Model,
    settings: &extensions::Settings,
    provider: &provider::Provider,
    width: u16,
) -> io::Result<()> {
    if width > 0 && extensions::generation(settings).is_some() {
        let facts = snapshot(model, settings, provider, width).map_err(io::Error::other)?;
        view.input.send_if_modified(|previous| {
            if previous.as_ref() == Some(&facts) {
                return false;
            }
            *previous = Some(facts);
            true
        });
    }
    Ok(())
}

pub fn error(view: &View) -> Option<String> {
    let frame = view.output.borrow();
    let render = frame.error.as_ref();
    let cause = frame.rejection.as_ref().or(render)?.clone();
    drop(frame);
    Some(format!("Statusline error: {cause}"))
}

pub fn rows(view: &View) -> domain::Rows {
    view.output.borrow().rows.clone()
}

pub async fn changed(view: &mut View) -> io::Result<()> {
    view.output.changed().await.map_err(io::Error::other)
}
