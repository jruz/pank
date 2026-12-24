use crate::{chat, provider, runtime, transport};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Status request failed")]
    Http(#[from] reqwest::Error),
    #[error(transparent)]
    Runtime(#[from] runtime::Error),
    #[error(transparent)]
    Transport(#[from] transport::Error),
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
    let settings = runtime::transport(&mut adapter, provider)?;
    let url = transport::address(&endpoint, port)?;
    let request = |headers| {
        let target = url.clone();
        client.get(target).headers(headers)
    };
    let response = transport::send(client, port, &settings, request).await?;
    let raw = response.error_for_status()?.text().await?;
    let windows: Vec<chat::Window> =
        runtime::translate(&mut adapter, provider, "status-windows", raw)?;
    let mut metrics = chat::Metrics::default();
    for window in windows {
        match runtime::slot(&mut adapter, provider, window.minutes)? {
            runtime::Slot::Short => metrics.five_hour = Some(window),
            runtime::Slot::Long => metrics.weekly = Some(window),
            runtime::Slot::Ignore => {}
        }
    }
    Ok(metrics)
}
