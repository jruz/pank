use crate::{
    catalogs,
    events::{self, Action, Delivery, Event, Notice},
    pending::{self, Fetch, Pending},
    provider_endpoints,
};
use pank_gleam::{Error, domain::ExtensionId, host};
use std::time::Duration;
use tokio::sync::watch;

pub type Permission =
    std::sync::Arc<dyn Fn(&ExtensionId, &Effect) -> Result<(), Error> + Sync + Send>;
pub struct Invocation {
    pub caller: ExtensionId,
    pub cancellation: watch::Receiver<bool>,
    pub delivery: Delivery,
    pub permission: Permission,
}
struct Execution {
    action: Effect,
    delivery: Delivery,
    pending: Pending,
    permission: Permission,
}

pub enum Effect {
    Fetch(Fetch),
    Notice(Notice),
    ResetBase { owner: String },
    SaveBase { owner: String, url: String },
    SaveModels { owner: String, rows: String },
    Timer { key: String, delay: Duration },
}

pub enum Outcome {
    InvalidBase,
    Notified,
    Received(Event),
    Stored,
}

fn failed(error: impl std::fmt::Display) -> Error {
    let reason = error.to_string();
    Error::Effect(reason)
}

async fn execute(
    pending: &mut Pending,
    delivery: &Delivery,
    effect: Effect,
) -> Result<Outcome, Error> {
    match effect {
        Effect::Fetch(request) => {
            let response = pending::exchange(pending, request).map_err(failed)?;
            let event = response.await;
            let result = Outcome::Received(event);
            Ok(result)
        }
        Effect::Timer { key, delay } => {
            let event = pending::elapsed(key, delay).await;
            let result = Outcome::Received(event);
            Ok(result)
        }
        Effect::Notice(notice) => {
            let action = Action::Notice(notice);
            events::apply(delivery, action);
            Ok(Outcome::Notified)
        }
        Effect::SaveModels { owner, rows } => {
            catalogs::save(&owner, &rows).map_err(failed)?;
            Ok(Outcome::Stored)
        }
        Effect::SaveBase { owner, url } => {
            if provider_endpoints::save(&owner, &url).map_err(failed)? {
                Ok(Outcome::Stored)
            } else {
                Ok(Outcome::InvalidBase)
            }
        }
        Effect::ResetBase { owner } => {
            provider_endpoints::reset(&owner).map_err(failed)?;
            Ok(Outcome::Stored)
        }
    }
}

async fn check(id: &ExtensionId, work: &Execution) -> Result<(), Error> {
    (work.permission)(id, &work.action)
}
async fn perform<P>(
    _: &host::Scope<'_, P>,
    mut work: Execution,
) -> Result<(Outcome, Pending), Error>
where
    P: Sync,
{
    let value = execute(&mut work.pending, &work.delivery, work.action).await?;
    Ok((value, work.pending))
}
fn dispatch(
    invocation: &Invocation,
    pending: Pending,
    action: Effect,
) -> futures_util::future::BoxFuture<'_, Result<(Outcome, Pending), Error>> {
    Box::pin(async move {
        let scope = host::scope(&invocation.caller, &check, &invocation.cancellation);
        let delivery = invocation.delivery.clone();
        let permission = std::sync::Arc::clone(&invocation.permission);
        let execution = Execution {
            action,
            delivery,
            pending,
            permission,
        };
        host::dispatch(&scope, execution, perform).await
    })
}
pub async fn run<S, F, Update>(
    invocation: Invocation,
    mut pending: Pending,
    mut state: S,
    update: Update,
) -> Result<(), Error>
where
    Update: Fn(S, Option<Outcome>) -> F + Send,
    S: Send,
    F: Future<Output = Result<(Option<Effect>, S), Error>> + Send,
{
    let mut result = None;
    loop {
        let (action, next) = update(state, result).await?;
        let Some(action) = action else {
            break;
        };
        let (outcome, resources) = dispatch(&invocation, pending, action).await?;
        pending = resources;
        result = Some(outcome);
        state = next;
    }
    Ok(())
}
