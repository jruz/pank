use crate::{diagnostics, exchange, peers, transport};
use pank_gleam::{
    contracts::listener::{Effect, Event, Operation, Response},
    domain,
};
use std::{collections::BTreeMap, time};
use tokio::task;

#[derive(Clone)]
pub struct Mailbox {
    pub agent: peers::Agent,
    pub directory: String,
}
#[derive(serde::Deserialize)]
struct Grant {
    authentication: transport::Authentication,
    get: Option<String>,
    origin: Option<String>,
    post: Option<String>,
    server: String,
}

#[derive(Clone)]
pub struct Service {
    authentication: transport::Authentication,
    client: reqwest::Client,
    get: Option<String>,
    origin: String,
    post: Option<String>,
}

pub fn resolve(caller: &domain::ExtensionId) -> Result<Option<Service>, String> {
    let mut grants: BTreeMap<String, Grant> =
        serde_json::from_str(include_str!("../../extensions/services.json"))
            .map_err(|error| error.to_string())?;
    let name = domain::extension_name(caller);
    let Some(grant) = grants.remove(name) else {
        return Ok(None);
    };
    let Some(origin) = crate::config::variable(&grant.server)
        .map(|path| path.display().to_string())
        .or(grant.origin)
    else {
        return Ok(None);
    };
    let origin = origin.trim_end_matches('/').to_owned();
    let url = reqwest::Url::parse(&origin).map_err(|error| error.to_string())?;
    if !(url.scheme() == "https" || url.scheme() == "http" && url.host_str() == Some("127.0.0.1"))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(format!("Invalid service origin for {name}"));
    }
    let client = exchange::client().map_err(|error| error.to_string())?;
    let service = Service {
        origin,
        client,
        authentication: grant.authentication,
        get: grant.get,
        post: grant.post,
    };
    let configured = Some(service);
    Ok(configured)
}

pub async fn available(service: Option<&Service>) -> Result<bool, String> {
    let Some(service) = service else {
        return Ok(false);
    };
    transport::available(&service.authentication)
        .await
        .map_err(|error| error.to_string())
}
fn target(service: &Service, operation: Operation) -> Result<exchange::Fetch, String> {
    let (path, body) = match operation {
        Operation::Get(path)
            if service
                .get
                .as_ref()
                .is_some_and(|prefix| path.starts_with(prefix)) =>
        {
            (path, None)
        }
        Operation::Post { path, body } if service.post.as_ref() == Some(&path) => {
            let json = body.to_string();
            (path, Some(json))
        }
        Operation::Get(_) | Operation::Post { .. } => {
            let reason = "denied".into();
            return Err(reason);
        }
    };
    if path.contains(['#', '\\', '\r', '\n'])
        || path.contains("..")
        || path.to_ascii_lowercase().contains("%2e")
    {
        let reason = "denied".into();
        return Err(reason);
    }
    let endpoint = format!("{}{path}", service.origin);
    let transport = transport::Transport {
        authentication: service.authentication.clone(),
        endpoint,
        headers: Vec::new(),
        session_headers: Vec::new(),
    };
    Ok(exchange::Fetch {
        transport,
        body,
        key: String::new(),
        route: exchange::Route::Direct,
    })
}

async fn request(service: Option<Service>, operation: Operation) -> Result<Response, String> {
    let Some(service) = service else {
        let reason = "configuration".into();
        return Err(reason);
    };
    let fetch = target(&service, operation)?;
    let result = exchange::request(&service.client, None, &fetch)
        .await
        .map_err(|error| {
            let cause = exchange::failure(&error);
            diagnostics::failure_name(cause).to_owned()
        })?;
    if result.status.is_success() {
        let success = Response::Received(result.body);
        return Ok(success);
    }
    let retry_after = match result.retry_after {
        Some(delay) => u32::try_from(delay).map_err(|error| error.to_string())?,
        None => 0,
    };
    Ok(Response::Refused {
        status: result.status.as_u16(),
        retry_after,
    })
}
pub async fn fetch(service: Option<Service>, key: String, operation: Operation) -> Event {
    let result = match request(service, operation).await {
        Ok(reply) => reply,
        Err(reason) => Response::Unavailable(reason),
    };
    let elapsed = time::SystemTime::now().duration_since(time::UNIX_EPOCH);
    let seconds = elapsed
        .map_err(|error| error.to_string())
        .and_then(|duration| {
            let value = duration.as_secs();
            i64::try_from(value).map_err(|error| error.to_string())
        });
    match seconds {
        Ok(now) => Event::Fetched { key, result, now },
        Err(reason) => Event::Fetched {
            key,
            result: Response::Unavailable(reason),
            now: 0,
        },
    }
}

fn peer(mailbox: &Mailbox, effect: Effect) -> Result<Event, peers::Error> {
    let directory = peers::directory(&mailbox.directory)?;
    match effect {
        Effect::ListPeers => {
            let peers = peers::list(&directory)?;
            let data = serde_json::to_value(peers)?;
            {
                let reply = Event::Peers(data);
                Ok(reply)
            }
        }
        Effect::Send {
            recipient,
            message,
            urgent,
            reply_to,
        } => {
            let priority = if urgent { "urgent" } else { "normal" };
            let reply = (!reply_to.is_empty()).then_some(reply_to);
            let draft = serde_json::json!({"message":message,"priority":priority,"recipientId":recipient,"replyTo":reply,"senderId":mailbox.agent.id,"senderProjectPath":mailbox.agent.project_path});
            let raw = draft.to_string();
            let sent = peers::send(&directory, &raw)?;
            let data = serde_json::to_value(sent)?;
            {
                let queued = Event::Queued(data);
                Ok(queued)
            }
        }
        Effect::Exchange(_)
        | Effect::Respond(_)
        | Effect::Timer { .. }
        | Effect::Publish { .. }
        | Effect::Withdraw(_)
        | Effect::Fetch { .. }
        | Effect::CancelFetch(_)
        | Effect::CancelTimer(_)
        | Effect::Notice(_)
        | Effect::Display(_)
        | Effect::SubmitWith(..)
        | Effect::Submit(_)
        | Effect::Steer(_) => Err(peers::Error::Closed),
    }
}
pub async fn exchange(mailbox: Mailbox, effect: Effect) -> Event {
    match task::spawn_blocking(move || peer(&mailbox, effect)).await {
        Ok(Ok(reply)) => reply,
        Ok(Err(error)) => {
            let reason = error.to_string();
            Event::PeerError(reason)
        }
        Err(error) => {
            let reason = error.to_string();
            Event::PeerError(reason)
        }
    }
}
