use crate::{auth, chat, provider, runtime};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Auth(#[from] auth::Error),
    #[error("Status request failed")]
    Http(#[from] reqwest::Error),
    #[error(transparent)]
    Runtime(#[from] runtime::Error),
}

#[tracing::instrument(skip_all)]
pub async fn fetch(
    client: &reqwest::Client,
    port: Option<u16>,
    provider: &provider::Provider,
    directory: &std::path::Path,
) -> Result<chat::Metrics, Error> {
    let root = Some(directory);
    let mut runtime = runtime::adapter_policy(root).await?;
    let backend = provider::label(provider).to_ascii_lowercase();
    let endpoint: Option<String> = runtime::query(&mut runtime, "status-source", vec![backend])?;
    let Some(endpoint) = endpoint else {
        let metrics = chat::Metrics::default();
        return Ok(metrics);
    };
    let response = if let Some(port) = port {
        client
            .get(format!("http://127.0.0.1:{port}/status"))
            .send()
            .await?
    } else {
        let request = auth::codex(client, false).await?.build()?;
        let headers = request.headers().clone();
        let first = client.get(&endpoint).headers(headers).send().await?;
        if first.status() == reqwest::StatusCode::UNAUTHORIZED {
            let refreshed = auth::codex(client, true).await?.build()?;
            let refreshed_headers = refreshed.headers().clone();
            client
                .get(&endpoint)
                .headers(refreshed_headers)
                .send()
                .await?
        } else {
            first
        }
    };
    let raw = response.error_for_status()?.text().await?;
    let windows: Vec<chat::Window> = runtime::query(&mut runtime, "status-windows", vec![raw])?;
    let mut metrics = chat::Metrics::default();
    for window in windows {
        match runtime::window_slot(&mut runtime, window.minutes)? {
            runtime::Slot::Short => metrics.five_hour = Some(window),
            runtime::Slot::Long => metrics.weekly = Some(window),
            runtime::Slot::Ignore => {}
        }
    }
    Ok(metrics)
}
