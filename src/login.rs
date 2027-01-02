use crate::{accounts, auth};
use base64::{Engine as _, prelude::BASE64_URL_SAFE_NO_PAD as BASE64};
use reqwest::Url;
use sha2::{Digest as _, Sha256};
use std::{process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader},
    net::{TcpListener, TcpStream},
    time::timeout,
};

pub type Tokens = serde_json::Map<String, serde_json::Value>;

type Task<T> = futures_util::future::BoxFuture<'static, Result<T, Error>>;

pub struct Pending {
    callback: Task<Tokens>,
    opener: Option<Task<()>>,
    url: Url,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Account(#[from] accounts::Error),
    #[error("Cannot open the local browser")]
    Browser,
    #[error("Invalid browser login configuration")]
    Configuration,
    #[error("Authorization declined")]
    Denied,
    #[error("Authorization code exchange failed")]
    Exchange,
    #[error("Invalid browser login configuration")]
    InvalidUrl(#[source] Box<dyn std::error::Error + Send + Sync>),
    #[error("Cannot listen for the local browser callback")]
    Listener(#[from] std::io::Error),
    #[error("Cannot generate login challenge")]
    Random(#[from] getrandom::Error),
    #[error("Authorization code exchange failed")]
    Request(#[source] reqwest::Error),
    #[error("Login timed out")]
    Timeout(#[from] tokio::time::error::Elapsed),
}

fn secret() -> Result<String, Error> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes)?;
    let encoded = BASE64.encode(bytes);
    Ok(encoded)
}

fn configured_url(input: &str) -> Result<Url, Error> {
    Url::parse(input).map_err(|error| {
        let source = Box::new(error);
        Error::InvalidUrl(source)
    })
}

fn authorization(
    endpoint: &str,
    redirect: &str,
    scope: &str,
    state: &str,
    verifier: &str,
) -> Result<Url, Error> {
    let mut url = configured_url(endpoint)?;
    let issuer = configured_url(auth::TOKEN_ENDPOINT)?;
    if url.origin() != issuer.origin() || !url.username().is_empty() || url.password().is_some() {
        return Err(Error::Configuration);
    }
    let digest = Sha256::digest(verifier);
    let challenge = BASE64.encode(digest);
    url.query_pairs_mut().extend_pairs([
        ("client_id", auth::CLIENT_ID),
        ("redirect_uri", redirect),
        ("response_type", "code"),
        ("scope", scope),
        ("state", state),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
    ]);
    Ok(url)
}

async fn open(url: Url) -> Result<(), Error> {
    let program = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let address = url.as_str();
    let stdin = Stdio::null();
    let stdout = Stdio::null();
    let result = tokio::process::Command::new(program)
        .arg(address)
        .stdin(stdin)
        .stdout(stdout)
        .kill_on_drop(true)
        .output()
        .await;
    match result {
        Ok(output) if output.status.success() => Ok(()),
        Ok(output) => {
            tracing::debug!(status = %output.status, stderr_bytes = output.stderr.len(), "Browser launcher failed");
            Err(Error::Browser)
        }
        Err(error) => {
            tracing::debug!(kind = ?error.kind(), "Cannot start browser launcher");
            Err(Error::Browser)
        }
    }
}

fn callback(line: &str, redirect: &Url, state: &str) -> Option<Result<String, Error>> {
    let target = line.strip_prefix("GET ")?.split_once(' ')?.0;
    let Ok(url) = redirect.join(target) else {
        return None;
    };
    if url.origin() != redirect.origin() || url.path() != redirect.path() {
        return None;
    }
    let mut states = url.query_pairs().filter(|(key, _)| key == "state");
    if states.next()?.1 != state || states.next().is_some() {
        return None;
    }
    let code = authorization_code(&url);
    Some(code)
}

fn authorization_code(url: &Url) -> Result<String, Error> {
    let mut codes = url.query_pairs().filter(|(key, _)| key == "code");
    let Some((_, code)) = codes.next() else {
        return Err(Error::Denied);
    };
    if code.is_empty() || codes.next().is_some() || url.query_pairs().any(|(key, _)| key == "error")
    {
        return Err(Error::Denied);
    }
    let code = code.into_owned();
    Ok(code)
}

async fn receive(
    stream: &mut TcpStream,
    redirect: &Url,
    state: &str,
) -> std::io::Result<Option<Result<String, Error>>> {
    let mut line = String::new();
    let request = stream.take(16 * 1024);
    let mut reader = BufReader::new(request);
    reader.read_line(&mut line).await?;
    let result = callback(&line, redirect, state);
    let reply = match result {
        Some(_) => {
            "HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Type: text/plain\r\n\r\nReturn to the terminal to check sign-in status."
        }
        None => "HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n",
    };
    let bytes = reply.as_bytes();
    stream.write_all(bytes).await?;
    Ok(result)
}

async fn listen(listener: TcpListener, redirect: &Url, state: &str) -> Result<String, Error> {
    loop {
        let (mut stream, _) = listener.accept().await?;
        let pending = receive(&mut stream, redirect, state);
        let limit = Duration::from_secs(2);
        match timeout(limit, pending).await {
            Ok(Ok(Some(result))) => return result,
            Ok(Ok(None)) => tracing::debug!("Unrelated browser callback"),
            Ok(Err(error)) => tracing::debug!(kind = ?error.kind(), "Browser callback I/O failed"),
            Err(error) => tracing::debug!(%error, "Browser callback connection timed out"),
        }
    }
}

fn request_error(error: reqwest::Error) -> Error {
    if error.is_decode() {
        return Error::Exchange;
    }
    let source = error.without_url();
    Error::Request(source)
}

async fn exchange(code: &str, redirect: &str, verifier: &str) -> Result<Tokens, Error> {
    let redirects = reqwest::redirect::Policy::none();
    let client = reqwest::Client::builder()
        .redirect(redirects)
        .build()
        .map_err(request_error)?;
    let response = client
        .post(auth::TOKEN_ENDPOINT)
        .form(&[
            ("grant_type", "authorization_code"),
            ("client_id", auth::CLIENT_ID),
            ("code", code),
            ("redirect_uri", redirect),
            ("code_verifier", verifier),
        ])
        .send()
        .await
        .map_err(request_error)?;
    if !response.status().is_success() {
        return Err(Error::Exchange);
    }
    let mut tokens = response
        .json::<serde_json::Map<String, serde_json::Value>>()
        .await
        .map_err(request_error)?;
    tokens.retain(|key, value| {
        matches!(key.as_str(), "access_token" | "refresh_token" | "id_token") && value.is_string()
    });
    auth::headers(&tokens).map_err(accounts::Error::from)?;
    auth::required(&tokens, "refresh_token").map_err(accounts::Error::from)?;
    Ok(tokens)
}

fn browser(url: &Url) -> Task<()> {
    let address = url.clone();
    let task = open(address);
    Box::pin(task)
}

pub fn begin(profile: &pank_gleam::contracts::accounts::Provider) -> Result<Pending, Error> {
    let address = configured_url(&profile.redirect)?;
    if address.scheme() != "http" || address.host_str() != Some("localhost") {
        return Err(Error::Configuration);
    }
    let port = address.port().ok_or(Error::Configuration)?;
    let state = secret()?;
    let verifier = secret()?;
    let url = authorization(
        &profile.authorize,
        &profile.redirect,
        &profile.scope,
        &state,
        &verifier,
    )?;
    let socket = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port))?;
    socket.set_nonblocking(true)?;
    let listener = TcpListener::from_std(socket)?;
    let work = async move {
        let code = listen(listener, &address, &state).await?;
        let redirect = address.as_str();
        exchange(&code, redirect, &verifier).await
    };
    let timed = async move {
        let limit = Duration::from_secs(300);
        timeout(limit, work).await?
    };
    let callback = Box::pin(timed);
    let opener = browser(&url);
    Ok(Pending {
        callback,
        opener: Some(opener),
        url,
    })
}

pub fn reopen(pending: &mut Pending) {
    let opener = browser(&pending.url);
    pending.opener = Some(opener);
}

pub fn address(pending: &Pending) -> &str {
    pending.url.as_str()
}

pub async fn progress(pending: &mut Pending) -> Result<Tokens, Error> {
    if let Some(task) = &mut pending.opener {
        tokio::select! {
            result=&mut pending.callback=>return result,
            result=task=>{pending.opener=None;result?;}
        }
    }
    (&mut pending.callback).await
}
