use super::service::{self, MailboxRequest};
use pank_gleam::{
    Error,
    contracts::listener::{Effect, Event, Operation},
    domain, host,
};
use tokio::sync::watch;

pub type Response = Result<serde_json::Value, String>;

pub struct Completion {
    effects: Vec<Effect>,
    response: Response,
}

pub enum Step {
    Exchange(Exchange),
    Finish(Completion),
}

pub enum Exchange {
    Mailbox(MailboxRequest),
    Service(Operation),
}

pub fn into_parts(completion: Completion) -> (Vec<Effect>, Response) {
    (completion.effects, completion.response)
}

pub fn validate(mut effects: Vec<Effect>) -> Result<Step, String> {
    let last = effects.pop();
    if let Some(Effect::Respond(response)) = last {
        validate_pending(&effects)?;
        let completion = Completion { effects, response };
        let step = Step::Finish(completion);
        return Ok(step);
    }
    let request = match (effects.is_empty(), last) {
        (true, Some(Effect::Exchange(operation))) => Exchange::Service(operation),
        (true, Some(Effect::ListPeers)) => Exchange::Mailbox(MailboxRequest::List),
        (
            true,
            Some(Effect::Send {
                recipient,
                message,
                urgent,
                reply_to,
            }),
        ) => {
            let request = MailboxRequest::Send {
                recipient,
                message,
                urgent,
                reply_to,
            };
            Exchange::Mailbox(request)
        }
        _ => {
            let reason = "Tool update must end with one Respond or Reject".into();
            return Err(reason);
        }
    };
    let step = Step::Exchange(request);
    Ok(step)
}

fn authorize(service: bool, mailbox: bool, request: &Exchange) -> Result<(), Error> {
    let registered = match request {
        Exchange::Service(_) => service,
        Exchange::Mailbox(_) => mailbox,
    };
    if !registered {
        let reason = "No registered service or mailbox".into();
        let error = Error::Denied(reason);
        return Err(error);
    }
    Ok(())
}

pub async fn dispatch(
    caller: &domain::ExtensionId,
    service: Option<service::Service>,
    mailbox: Option<service::Mailbox>,
    operation: Exchange,
    stop: &watch::Receiver<bool>,
) -> Result<Event, Error> {
    let service_ready = service.is_some();
    let mailbox_ready = mailbox.is_some();
    let permission = async move |_: &domain::ExtensionId, request: &Exchange| {
        authorize(service_ready, mailbox_ready, request)
    };
    let scope = host::scope(caller, &permission, stop);
    host::dispatch(&scope, operation, async move |_, exchange| {
        let event = match exchange {
            Exchange::Service(query) => {
                let key = String::new();
                service::fetch(service, key, query).await
            }
            Exchange::Mailbox(request) => {
                let mailbox = mailbox.ok_or_else(|| {
                    let reason = "No registered mailbox".into();
                    Error::Denied(reason)
                })?;
                service::exchange(mailbox, request).await
            }
        };
        Ok(event)
    })
    .await
}

fn validate_pending(effects: &[Effect]) -> Result<(), String> {
    for effect in effects {
        match effect {
            Effect::Respond(_) => {
                let reason = "A reply requires a pending tool invocation".into();
                return Err(reason);
            }
            Effect::Exchange(_) | Effect::ListPeers | Effect::Send { .. } => {
                let reason = "Expected a tool invocation".into();
                return Err(reason);
            }
            Effect::Timer { .. }
            | Effect::Publish { .. }
            | Effect::Withdraw(_)
            | Effect::Fetch { .. }
            | Effect::CancelFetch(_)
            | Effect::CancelTimer(_)
            | Effect::Submit(_)
            | Effect::SteerWith(..)
            | Effect::Steer(_)
            | Effect::Notice(_)
            | Effect::Display(_)
            | Effect::SubmitWith(..) => {}
        }
    }
    Ok(())
}
