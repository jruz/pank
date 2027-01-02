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
    #[error("Cannot listen for the local browser callback")]
    Listener,
    #[error("Cannot generate login challenge")]
    Random,
    #[error("Login timed out")]
    Timeout,
}

fn secret() -> Result<String, Error> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|_error| Error::Random)?;
    let encoded = BASE64.encode(bytes);
    Ok(encoded)
}

fn authorization(
    endpoint: &str,
    redirect: &str,
    scope: &str,
    state: &str,
    verifier: &str,
) -> Result<Url, Error> {
    let mut url = Url::parse(endpoint).map_err(|_error| Error::Configuration)?;
    let issuer = Url::parse(auth::TOKEN_ENDPOINT).map_err(|_error| Error::Configuration)?;
    if url.origin() != issuer.origin() || !url.username().is_empty() || url.password().is_some() {
        return Err(Error::Configuration);
    }
    let challenge = BASE64.encode(Sha256::digest(verifier));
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
    let status = tokio::process::Command::new(program)
        .arg(url.as_str())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .status()
        .await
        .map_err(|_error| Error::Browser)?;
    if !status.success() {
        return Err(Error::Browser);
    }
    Ok(())
}

fn callback(line: &str, redirect: &Url, state: &str) -> Option<Result<String, Error>> {
    let target = line.strip_prefix("GET ")?.split_once(' ')?.0;
    let url = redirect.join(target).ok()?;
    if url.origin() != redirect.origin() || url.path() != redirect.path() {
        return None;
    }
    let mut states = url.query_pairs().filter(|(key, _)| key == "state");
    if states.next()?.1 != state || states.next().is_some() {
        return None;
    }
    let mut codes = url.query_pairs().filter(|(key, _)| key == "code");
    let Some((_, code)) = codes.next() else {
        return Some(Err(Error::Denied));
    };
    if code.is_empty() || codes.next().is_some() || url.query_pairs().any(|(key, _)| key == "error")
    {
        return Some(Err(Error::Denied));
    }
    Some(Ok(code.into_owned()))
}

async fn receive(
    stream: &mut TcpStream,
    redirect: &Url,
    state: &str,
) -> std::io::Result<Option<Result<String, Error>>> {
    let mut line = String::new();
    let mut reader = BufReader::new(stream.take(16 * 1024));
    reader.read_line(&mut line).await?;
    let result = callback(&line, redirect, state);
    let reply = match result {
        Some(_) => {
            "HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Type: text/plain\r\n\r\nReturn to the terminal to check sign-in status."
        }
        None => "HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n",
    };
    stream.write_all(reply.as_bytes()).await?;
    Ok(result)
}

async fn listen(listener: TcpListener, redirect: &Url, state: &str) -> Result<String, Error> {
    loop {
        let (mut stream, _) = listener.accept().await.map_err(|_error| Error::Listener)?;
        let pending = receive(&mut stream, redirect, state);
        if let Ok(Ok(Some(result))) = timeout(Duration::from_secs(2), pending).await {
            return result;
        }
    }
}

async fn exchange(code: &str, redirect: &str, verifier: &str) -> Result<Tokens, Error> {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_error| Error::Exchange)?;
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
        .map_err(|_error| Error::Exchange)?;
    if !response.status().is_success() {
        return Err(Error::Exchange);
    }
    let mut tokens = response
        .json::<serde_json::Map<String, serde_json::Value>>()
        .await
        .map_err(|_error| Error::Exchange)?;
    tokens.retain(|key, value| {
        matches!(key.as_str(), "access_token" | "refresh_token" | "id_token") && value.is_string()
    });
    auth::headers(&tokens).map_err(accounts::Error::from)?;
    auth::required(&tokens, "refresh_token").map_err(accounts::Error::from)?;
    Ok(tokens)
}

pub fn begin(profile: &pank_gleam::contracts::accounts::Provider) -> Result<Pending, Error> {
    let address = Url::parse(&profile.redirect).map_err(|_error| Error::Configuration)?;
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
    let socket = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port))
        .map_err(|_error| Error::Listener)?;
    socket
        .set_nonblocking(true)
        .map_err(|_error| Error::Listener)?;
    let listener = TcpListener::from_std(socket).map_err(|_error| Error::Listener)?;
    let work = async move {
        let code = listen(listener, &address, &state).await?;
        exchange(&code, address.as_str(), &verifier).await
    };
    let callback = Box::pin(async move {
        timeout(Duration::from_secs(300), work)
            .await
            .map_err(|_error| Error::Timeout)?
    });
    let opener: Task<()> = Box::pin(open(url.clone()));
    Ok(Pending {
        callback,
        opener: Some(opener),
        url,
    })
}

pub fn reopen(pending: &mut Pending) {
    pending.opener = Some(Box::pin(open(pending.url.clone())));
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
