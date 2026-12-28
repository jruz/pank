use crate::{
    config::Script,
    delay, extensions, hooks,
    modules::{self, Extension},
    pause, provider, retry, ui,
    watch::{self as files, Changes},
};
use serde_json::Value;
use std::{collections, future, io, path, time};
use tokio::sync::watch;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("{0}")]
    Script(&'static str),
    #[error(transparent)]
    Watch(#[from] files::Error),
}

fn extension_facts(model: &ui::Model) -> Value {
    let mut facts = model.published.clone();
    if let Some(custom) = model.facts.as_object() {
        let fields = custom.clone();
        facts.extend(fields);
    }
    Value::Object(facts)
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
    let clock = match time::SystemTime::now().duration_since(time::UNIX_EPOCH) {
        Ok(now) => {
            let seconds = now.as_secs();
            Some(seconds)
        }
        Err(error) => {
            tracing::warn!(%error);
            None
        }
    };
    serde_json::json!({
        "terminal": terminal,
        "status": match &model.status {
            ui::Status::Pending => "pending",
            ui::Status::Unavailable => "unavailable",
            ui::Status::Ready => "ready",
            ui::Status::Failed(_) => "failed",
        },
        "model": {"name":provider.model,"effort":crate::provider::thinking_text(&provider.effort),
            "effort-source":provider.effort_source,"settings":provider.settings,"maximum":provider.maximum,
            "modes":active_modes,"context":details.context,"cache-seconds":details.cache_seconds},
        "presets":presets,
        "provider":provider.name,
        "account":details.label,
        "session":{
            "id":model.session,
            "has-user-input":model.transcript.rows.iter().any(|row| matches!(row,crate::transcript::Row::User(..))),
            "reasoning":model.transcript.reasoning,
            "frame":model.spinner_enabled.then_some(model.spinner),
            "state":ui::phase(model),
            "path":model.path
        },
        "measurements":{"input":data.input,"requests":data.requests,"quotas":data.quotas},
        "pauses":pauses,
        "retries":retries,
        "time":clock,
        "main":{"jobs":model.processes,"tools":model.transcript.tools.log.running},
        "workers":{"active":model.agents,"jobs":model.worker_jobs,"tools":model.worker_tools},
        "hook":model.hook.map(crate::hook_activity::legacy),
        "hook-status":model.hook,
        "extensions":extension_facts(model)
    })
}

async fn read(file: &path::Path) -> io::Result<String> {
    use tokio::io::AsyncReadExt as _;
    let meta = tokio::fs::metadata(file).await?;
    if !meta.is_file() || meta.len() > 0x0001_0000 {
        let error = io::Error::other("Expected a regular file of at most 64 KiB");
        return Err(error);
    }
    let mut text = String::new();
    let source = tokio::fs::File::open(file).await?;
    source.take(0x0001_0001).read_to_string(&mut text).await?;
    if text.len() > 0x0001_0000 {
        let error = io::Error::other("File exceeded 64 KiB");
        return Err(error);
    }
    Ok(text)
}

async fn sources(
    scripts: Vec<Script>,
) -> Result<collections::BTreeMap<String, path::PathBuf>, Error> {
    if !modules::customized(&scripts) {
        let empty = collections::BTreeMap::new();
        return Ok(empty);
    }
    let missing = Error::Script("Expected fact sources");
    let inputs = hooks::invoke(scripts, "fact-sources", &[])
        .await
        .map_err(Error::Script)?
        .ok_or(missing)?;
    let files = serde_json::from_str(&inputs)?;
    Ok(files)
}

async fn collect(
    scripts: &[Script],
    inputs: &collections::BTreeMap<String, path::PathBuf>,
) -> Result<Value, Error> {
    let mut data = serde_json::Map::new();
    for (name, file) in inputs {
        let (state, text) = match read(file).await {
            Ok(text) => ("ready", text),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                tracing::trace!(%error);
                ("missing", String::new())
            }
            Err(error) => {
                tracing::warn!(%error, %name);
                ("invalid", String::new())
            }
        };
        let args = [name.as_str(), state, text.as_str()];
        let publisher = scripts.to_vec();
        let result = hooks::invoke(publisher, "publish-facts", &args)
            .await
            .map_err(Error::Script)?;
        if let Some(raw) = result {
            let value = serde_json::from_str(&raw)?;
            let key = name.clone();
            data.insert(key, value);
        }
    }
    let value = Value::Object(data);
    Ok(value)
}

fn publish(sender: &watch::Sender<Value>, result: Result<Value, Error>) {
    let next = match result {
        Ok(data) => data,
        Err(error) => {
            tracing::error!(%error);
            serde_json::json!({})
        }
    };
    sender.send_if_modified(|current| {
        if *current == next {
            return false;
        }
        *current = next;
        true
    });
}

async fn follow(scripts: &[Script], sender: &watch::Sender<Value>) -> Result<(), Error> {
    let definitions = scripts.to_vec();
    let inputs = sources(definitions).await?;
    let paths = inputs.values().cloned().collect::<Vec<_>>();
    let mut updates = files::files(&paths)?;
    while !sender.is_closed() {
        files::changed(&mut updates).await;
        let result = collect(scripts, &inputs).await;
        publish(sender, result);
    }
    Ok(())
}

async fn observe(directory: &path::Path, sender: &watch::Sender<Value>) {
    let result = match modules::scripts(Extension::Facts, directory).await {
        Ok(scripts) => follow(&scripts, sender).await,
        Err(error) => {
            let failure = Error::Io(error);
            Err(failure)
        }
    };
    if let Err(error) = result {
        let failure = Err(error);
        publish(sender, failure);
        future::pending::<()>().await;
    }
}

pub fn subscribe(directory: path::PathBuf, changes: &Changes) -> watch::Receiver<Value> {
    let empty = serde_json::json!({});
    let (sender, receiver) = watch::channel(empty);
    let mut updates = changes.clone();
    tokio::spawn(async move {
        updates.mark_unchanged();
        loop {
            tokio::select! {
                () = sender.closed() => return,
                () = files::changed(&mut updates) => {}
                () = observe(&directory, &sender) => {}
            }
        }
    });
    receiver
}
