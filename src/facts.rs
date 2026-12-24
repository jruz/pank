use crate::{chat, config, hooks, provider, ui};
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

#[derive(Default)]
pub struct Measurements {
    pub input: Option<u32>,
    pub quotas: Vec<Quota>,
    pub requests: Vec<Usage>,
}

#[derive(serde::Serialize)]
pub struct Usage {
    cached: Option<u32>,
    input: u32,
    model: String,
    provider: &'static str,
}

#[derive(serde::Serialize)]
pub struct Quota {
    account: &'static str,
    long: Option<chat::Window>,
    provider: &'static str,
    short: Option<chat::Window>,
}

pub fn measure(data: &mut Measurements, owner: &provider::Provider, metrics: &chat::Metrics) {
    let provider = provider::identifier(owner);
    if let Some(usage) = &metrics.usage {
        data.input = Some(usage.input_tokens);
        data.requests
            .retain(|entry| entry.provider != provider || entry.model != owner.model);
        data.requests.push(Usage {
            provider,
            model: owner.model.clone(),
            input: usage.input_tokens,
            cached: usage
                .input_tokens_details
                .as_ref()
                .and_then(|details| details.cached_tokens),
        });
    }
    if metrics.five_hour.is_none() && metrics.weekly.is_none() {
        return;
    }
    let account = provider::label(owner);
    let existing = data
        .quotas
        .iter_mut()
        .find(|quota| quota.provider == provider && quota.account == account);
    if let Some(quota) = existing {
        if metrics.five_hour.is_some() {
            quota.short.clone_from(&metrics.five_hour);
        }
        if metrics.weekly.is_some() {
            quota.long.clone_from(&metrics.weekly);
        }
        return;
    }
    data.quotas.push(Quota {
        provider,
        account,
        short: metrics.five_hour.clone(),
        long: metrics.weekly.clone(),
    });
}

pub fn snapshot(model: &ui::Model, provider: &provider::Provider, context: Option<u32>) -> Value {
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
        "status": match &model.status {
            ui::Status::Pending => "pending",
            ui::Status::Unavailable => "unavailable",
            ui::Status::Ready => "ready",
            ui::Status::Failed(_) => "failed",
        },
        "model": {"name":provider.model,"effort":crate::provider::thinking_text(&provider.effort),"context":context},
        "provider":provider::identifier(provider),
        "account":provider::label(provider),
        "session":{"state":ui::phase(model),"path":model.path},
        "measurements":{"input":data.input,"requests":data.requests,"quotas":data.quotas},
        "time":clock,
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
