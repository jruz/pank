use crate::{config, hooks, provider, ui};
use serde_json::Value;
use std::{io, path, time};
use tokio::sync::watch;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("{0}")]
    Script(&'static str),
}

pub fn snapshot(model: &ui::Model, provider: &provider::Provider) -> Value {
    let metrics = &model.metrics;
    let usage = metrics.usage.as_ref();
    let cached = usage
        .and_then(|data| data.input_tokens_details.as_ref())
        .and_then(|details| details.cached_tokens);
    let clock = time::SystemTime::now().duration_since(time::UNIX_EPOCH);
    let minutes = |reset: Option<u64>| match &clock {
        Ok(now) => {
            let seconds = now.as_secs();
            reset.map(|epoch| epoch.saturating_sub(seconds).div_ceil(60))
        }
        Err(error) => {
            tracing::warn!(%error);
            None
        }
    };
    let limits = [&metrics.five_hour, &metrics.weekly].map(|window| {
        window.as_ref().map(|limit| {
        serde_json::json!({"used":limit.used_percent,"minutes":minutes(limit.reset_at)})
    })
    });
    let [short, long] = limits;
    serde_json::json!({
        "status": match &model.status {
            ui::Status::Pending => "pending",
            ui::Status::Unavailable => "unavailable",
            ui::Status::Ready => "ready",
            ui::Status::Failed(_) => "failed",
        },
        "model": {"name":provider.model,"effort":provider.effort},
        "provider":provider::label(provider).to_ascii_lowercase(),
        "account":provider::label(provider),
        "session":{"state":ui::phase(model),"path":model.path},
        "usage":{"input":usage.map(|data| data.input_tokens),"cached":cached},
        "limits":{"short":short,"long":long},
        "main":{"jobs":model.processes,"tools":model.transcript.tools.log.running},
        "workers":{"active":model.agents,"jobs":model.worker_jobs,"tools":model.worker_tools},
        "extensions":model.facts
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

pub async fn collect(source: &path::Path) -> Result<Value, Error> {
    let scripts = config::source(source).await?;
    let mut data = serde_json::Map::new();
    if scripts.is_empty() {
        let empty = Value::Object(data);
        return Ok(empty);
    }
    let definitions = scripts.clone();
    let missing = Error::Script("Expected fact sources");
    let sources = hooks::invoke_source(definitions, "fact-sources", &[])
        .await
        .map_err(Error::Script)?
        .ok_or(missing)?;
    let inputs: std::collections::BTreeMap<String, String> = serde_json::from_str(&sources)?;
    for (name, input) in inputs {
        let file = path::Path::new(&input);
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
        let publisher = scripts.clone();
        let result = hooks::invoke_source(publisher, "publish-facts", &args)
            .await
            .map_err(Error::Script)?;
        if let Some(raw) = result {
            let value = serde_json::from_str(&raw)?;
            data.insert(name, value);
        }
    }
    let value = Value::Object(data);
    Ok(value)
}

pub fn subscribe(file: path::PathBuf) -> watch::Receiver<Value> {
    let empty = serde_json::json!({});
    let (sender, receiver) = watch::channel(empty);
    tokio::spawn(async move {
        loop {
            let result = tokio::select! {
                () = sender.closed() => return,
                result = collect(&file) => result,
            };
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
            let period = time::Duration::from_secs(2);
            tokio::time::sleep(period).await;
        }
    });
    receiver
}
