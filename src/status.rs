use crate::{
    chat,
    diagnostics::{self, Diagnosis, Failure, Stage},
    provider, runtime, transport,
};
use tracing::Instrument as _;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Status request failed")]
    Http(#[from] reqwest::Error),
    #[error(transparent)]
    Runtime(#[from] runtime::Error),
    #[error(transparent)]
    Transport(#[from] transport::Error),
}

fn diagnose(error: &Error) -> Diagnosis {
    let failure = match error {
        Error::Http(failure) => return transport::rejected(failure, Stage::Response),
        Error::Transport(failure) => return transport::diagnose(failure),
        Error::Runtime(runtime::Error::Json(_)) => Failure::Protocol,
        Error::Runtime(_) => Failure::Extension,
    };
    Diagnosis {
        failure,
        stage: Stage::Response,
        status: None,
    }
}

#[tracing::instrument(skip_all)]
pub async fn fetch(
    client: &reqwest::Client,
    port: Option<u16>,
    provider: &provider::Provider,
    directory: &std::path::Path,
) -> Result<chat::Metrics, Error> {
    let root = Some(directory);
    let mut adapter = runtime::adapter_policy(root).await?;
    let name = provider.name.clone();
    let endpoint: Option<String> = runtime::query(&mut adapter, "provider-status", vec![name])?;
    let Some(endpoint) = endpoint else {
        let metrics = chat::Metrics::default();
        return Ok(metrics);
    };
    let mut trace = diagnostics::begin("status", provider);
    let span = diagnostics::enter(&mut trace, Stage::Send);
    let result = load(client, port, provider, &mut adapter, &endpoint)
        .instrument(span)
        .await;
    match &result {
        Ok(_) => diagnostics::complete(trace),
        Err(error) => {
            let diagnosis = diagnose(error);
            diagnostics::fail(&mut trace, diagnosis);
        }
    }
    result
}

async fn load(
    client: &reqwest::Client,
    port: Option<u16>,
    provider: &provider::Provider,
    adapter: &mut runtime::Adapter,
    endpoint: &str,
) -> Result<chat::Metrics, Error> {
    let settings = runtime::transport(adapter, provider)?;
    let url = transport::address(endpoint, port)?;
    let request = |headers| {
        let target = url.clone();
        client.get(target).headers(headers)
    };
    let response = transport::send(client, port, &settings, None, request).await?;
    let raw = response.error_for_status()?.text().await?;
    let windows: Vec<chat::Window> = runtime::translate(adapter, provider, "status-windows", raw)?;
    let mut metrics = chat::Metrics::default();
    for window in windows {
        match runtime::slot(adapter, provider, window.minutes)? {
            runtime::Slot::Short => metrics.five_hour = Some(window),
            runtime::Slot::Long => metrics.weekly = Some(window),
            runtime::Slot::Ignore => {}
        }
    }
    Ok(metrics)
}
