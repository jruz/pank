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
) -> Result<chat::Metrics, Error> {
    let selected = Some(provider);
    let mut adapter = runtime::adapter_policy(selected).await?;
    let endpoint = runtime::status_endpoint(&adapter, provider)?;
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
            diagnostics::fail(&mut trace, diagnosis, None);
        }
    }
    result
}

async fn load(
    client: &reqwest::Client,
    port: Option<u16>,
    provider: &provider::Provider,
    adapter: &mut crate::providers::Adapter,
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
    let data = serde_json::from_str(&raw).map_err(runtime::Error::Json)?;
    let event = pank_gleam::contracts::provider::Event::Status(data);
    let pank_gleam::contracts::provider::Reply::Windows(rows) =
        runtime::request(adapter, provider, event)?
    else {
        let action = runtime::Error::Action("status windows");
        let error = Error::Runtime(action);
        return Err(error);
    };
    let windows: Vec<chat::Window> = {
        let array = serde_json::Value::Array(rows);
        serde_json::from_value(array)
    }
    .map_err(runtime::Error::Json)?;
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
