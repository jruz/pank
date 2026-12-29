use crate::{
    catalogs, config,
    events::{self, Delivery, Notice},
    executor::{self, Effect, Outcome},
    pending::{self, Fetch, Route},
    provider_endpoints, provider_grants as grants,
    providers::{self, Registration},
    transport::Transport,
};
use pank_gleam::{
    Error,
    contracts::{
        self,
        account::{self, Event, Stage},
    },
    domain::{self, ExtensionId},
};
use std::{io, path::Path, sync::Arc, time::Duration};
use tokio::sync::{Mutex, watch};

type Handler = contracts::Feature<Event, account::Effect>;
pub struct Unit {
    cancellation: Option<watch::Sender<bool>>,
    command: String,
    handler: Arc<Mutex<Handler>>,
    registration: &'static Registration,
    source: String,
}
fn scope(reg: &Registration) -> Result<Option<&'static grants::Grant>, Error> {
    let grant = providers::grant_for(reg.owner).map_err(failed)?;
    let permitted = grant.filter(|entry| entry.handler.as_deref() == Some(reg.file));
    Ok(permitted)
}
async fn load(registration: &'static Registration, source: String) -> io::Result<Unit> {
    let mut session = providers::session()?;
    let mut policy = contracts::load(&mut session, &account::HANDLER, &source)
        .await
        .map_err(io::Error::other)?;
    let subscription = contracts::request(&mut policy, Event::Subscribe)
        .await
        .map_err(io::Error::other)?;
    let account::Effect::Listen(command) = subscription else {
        let error = io::Error::other("Expected a command subscription");
        return Err(error);
    };
    if !command.starts_with('/') || command.len() < 2 || command.contains(char::is_whitespace) {
        let error = io::Error::other("Invalid command subscription");
        return Err(error);
    }
    Ok(Unit {
        registration,
        source,
        command,
        handler: {
            let guarded = Mutex::new(policy);
            Arc::new(guarded)
        },
        cancellation: None,
    })
}
async fn refresh_one(
    units: &mut Vec<Unit>,
    directory: &Path,
    registration: &'static Registration,
) -> io::Result<()> {
    let selected = match config::gleam(registration.file) {
        Some(path) => config::optional(path).await?,
        None if config::discover() => {
            let path = directory.join(registration.file);
            config::optional(&path).await?
        }
        None => None,
    };
    let source = match selected {
        Some(text) => text,
        None => registration.source.to_owned(),
    };
    let old = units
        .iter_mut()
        .find(|unit| unit.registration.file == registration.file);
    if old.as_ref().is_some_and(|unit| unit.source == source) {
        let unchanged = ();
        return Ok(unchanged);
    }
    let next = load(registration, source).await?;
    if next.source != registration.source {
        let bundled = registration.source.to_owned();
        let original = load(registration, bundled).await?;
        if original.command != next.command {
            let error = io::Error::other("Command subscription not permitted");
            return Err(error);
        }
    }
    if let Some(unit) = old {
        *unit = next;
    } else {
        units.push(next);
    }
    Ok(())
}
pub async fn refresh(units: &mut Vec<Unit>, directory: &Path, bus: &events::Bus) {
    let handlers = match providers::handlers() {
        Ok(handlers) => handlers,
        Err(error) => {
            let message = error.to_string();
            let notice = Notice::Feedback(message);
            events::notify(bus, notice);
            return;
        }
    };
    for registration in handlers {
        if let Err(error) = refresh_one(units, directory, registration).await {
            let message = format!("{}: {error}", registration.file);
            let notice = Notice::Feedback(message);
            events::notify(bus, notice);
        }
    }
}
fn failed(error: impl std::fmt::Display) -> Error {
    let reason = error.to_string();
    Error::Effect(reason)
}
fn endpoint(owner: &str) -> Result<String, Error> {
    let saved = provider_endpoints::read(owner).map_err(failed)?;
    let base = saved
        .as_deref()
        .map_or("", |url| url.trim_end_matches('/'))
        .to_owned();
    Ok(base)
}
fn allowed(
    reg: &Registration,
    caller: &ExtensionId,
    effect: &Effect,
    target: Option<&str>,
) -> Result<(), Error> {
    let denied = || {
        let file = reg.file.to_owned();
        Error::Denied(file)
    };
    if domain::extension_name(caller) != reg.file {
        let error = denied();
        return Err(error);
    }
    let grant = scope(reg)?;
    let permitted = match effect {
        Effect::Notice(Notice::Feedback(_)) | Effect::Timer { .. } => true,
        Effect::Notice(_) => false,
        Effect::SaveModels { owner, .. } => grant.is_some() && owner == reg.owner,
        Effect::SaveBase { owner, url } => {
            let requested = url.as_str();
            owner == reg.owner && target == Some(requested)
        }
        Effect::ResetBase { owner } => owner == reg.owner && target == Some("reset"),
        Effect::Fetch(fetch) => {
            let saved = endpoint(reg.owner)?;
            let transport = &fetch.transport;
            grants::permits(
                grant,
                &saved,
                &transport.authentication,
                &transport.endpoint,
            )
        }
    };
    if !permitted {
        let error = denied();
        return Err(error);
    }
    Ok(())
}
fn response(owner: &str, stage: Stage, event: events::Event) -> Result<Event, Error> {
    if matches!(event, events::Event::Timer { .. }) {
        let resumed = Event::Resume(stage);
        return Ok(resumed);
    }
    if let events::Event::Response {
        status,
        failure,
        retry_after,
        body,
        ..
    } = event
    {
        let saved = match catalogs::read(owner).map_err(failed)? {
            Some(rows) => serde_json::from_str(&rows).map_err(failed)?,
            None => Vec::new(),
        };
        let seconds = retry_after.map_or(0, u128::from);
        let delay = u32::try_from(seconds).map_err(failed)?;
        Ok(Event::Response {
            stage,
            status,
            failure: match failure {
                None => String::new(),
                Some(reason) => reason.to_owned(),
            },
            retry_after: delay,
            body,
            base: endpoint(owner)?,
            saved,
        })
    } else {
        let reason = "Expected timer or HTTP result".into();
        let error = Error::Effect(reason);
        Err(error)
    }
}
fn input(
    owner: &str,
    arguments: &str,
    stage: Stage,
    result: Option<Outcome>,
) -> Result<Event, Error> {
    match result {
        None => Ok(Event::Command {
            arguments: arguments.to_owned(),
            base: endpoint(owner)?,
        }),
        Some(Outcome::Notified) => {
            let event = Event::Resume(stage);
            Ok(event)
        }
        Some(Outcome::Stored) => Ok(Event::Stored {
            stage,
            base: endpoint(owner)?,
        }),
        Some(Outcome::InvalidBase) => Ok(Event::InvalidBase),
        Some(Outcome::Received(event)) => response(owner, stage, event),
    }
}
fn effect(reg: &Registration, reply: account::Effect) -> Result<(Option<Effect>, Stage), Error> {
    let owner = reg.owner.to_owned();
    let key = reg.file.to_owned();
    let (effect, next) = match reply {
        account::Effect::Listen(_) => {
            let error = Error::Denied(key);
            return Err(error);
        }
        account::Effect::Notice(text, next) => {
            let notice = Notice::Feedback(text);
            (Effect::Notice(notice), next)
        }
        account::Effect::Timer(ms, next) => (
            Effect::Timer {
                key,
                delay: Duration::from_millis(ms),
            },
            next,
        ),
        account::Effect::Request {
            url,
            auth,
            headers,
            next,
        } => {
            let transport = Transport {
                authentication: providers::authentication(&auth),
                endpoint: url,
                headers,
                session_headers: Vec::new(),
            };
            let request = Fetch {
                body: None,
                key,
                route: Route::Provider,
                transport,
            };
            (Effect::Fetch(request), next)
        }
        account::Effect::SaveModels(rows, next) => {
            if rows.is_empty() {
                return {
                    let reason = "Empty model catalog".into();
                    let error = Error::Effect(reason);
                    Err(error)
                };
            }
            let rows = serde_json::to_string(&rows).map_err(failed)?;
            (Effect::SaveModels { owner, rows }, next)
        }
        account::Effect::SaveBase(url) => (Effect::SaveBase { owner, url }, Stage::Endpoint),
        account::Effect::ResetBase => (Effect::ResetBase { owner }, Stage::Endpoint),
        account::Effect::Done => return Ok((None, Stage::End)),
    };
    Ok((Some(effect), next))
}
async fn handle(
    reg: &'static Registration,
    handler: Arc<Mutex<Handler>>,
    delivery: &Delivery,
    args: String,
    port: Option<u16>,
    cancel: watch::Receiver<bool>,
) -> Result<(), Error> {
    let file = reg.file.to_owned();
    let caller = domain::extension(file).map_err(failed)?;
    let target = scope(reg)?
        .and_then(|grant| grant.endpoint_command.as_deref())
        .and_then(|prefix| args.strip_prefix(prefix))
        .map(str::to_owned);
    let permission = Arc::new(move |id: &ExtensionId, effect: &Effect| {
        let requested = target.as_deref();
        allowed(reg, id, effect, requested)
    });
    let invocation = executor::Invocation {
        caller,
        permission,
        delivery: delivery.clone(),
        cancellation: cancel,
    };
    let pending = pending::new(port);
    let args = args.as_str();
    executor::run(invocation, pending, Stage::End, |stage, result| {
        let handler = Arc::clone(&handler);
        async move {
            let event = input(reg.owner, args, stage, result)?;
            let mut policy = handler.lock_owned().await;
            let reply = contracts::request(&mut policy, event).await?;
            drop(policy);
            effect(reg, reply)
        }
    })
    .await
}
pub fn deliver(units: &mut [Unit], delivery: &Delivery, port: Option<u16>) {
    if delivery.name != "command" {
        return;
    }
    let Some(name) = delivery
        .payload
        .get("command")
        .and_then(serde_json::Value::as_str)
    else {
        return;
    };
    for unit in units.iter_mut().filter(|unit| unit.command == name) {
        let Some(args) = delivery
            .payload
            .get("arguments")
            .and_then(serde_json::Value::as_str)
        else {
            return;
        };
        let args = args.to_owned();
        let delivery = delivery.clone();
        let handler = Arc::clone(&unit.handler);
        let reg = unit.registration;
        let (stop, cancel) = watch::channel(false);
        unit.cancellation = Some(stop);
        tokio::spawn(async move {
            let operation = handle(reg, handler, &delivery, args, port, cancel);
            tokio::select! {
            biased;
            ()=events::cancelled(&delivery.source)=>{},
            result=operation=>if let Err(error)=result && !matches!(error,Error::Cancelled){
            let notice=Notice::Feedback(format!("{}: {error}",reg.file));events::apply(&delivery,events::Action::Notice(notice));
            }
            }
        });
    }
}
