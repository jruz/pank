use crate::{
    Error, Module, Profile, Program, Session, compile,
    domain::{Effect, Event, ExtensionId, Facts},
    invoke,
};
use tokio::sync::watch;

pub struct View(Program);

pub struct Handler {
    caller: ExtensionId,
    program: Program,
}

const FACTS: &str = include_str!("../../../extensions/src/pank/facts.gleam");
const ACTIONS: &str = include_str!("../../../extensions/src/pank/actions.gleam");
const RENDER: &str = "import extension
import pank/facts
pub fn render(data: facts.Facts) -> String { extension.render(data) }";
const UPDATE: &str = "import extension
import pank/actions
pub fn update(event: actions.Event) -> actions.Effect { extension.update(event) }";

fn module(name: &str, source: &str) -> Module {
    Module {
        name: name.into(),
        source: source.into(),
    }
}

pub async fn view(session: &mut Session, source: &str) -> Result<(View, Profile), Error> {
    let modules = vec![
        module("pank/facts", FACTS),
        module("extension", source),
        module("pank_entry", RENDER),
    ];
    let (program, profile) = compile(session, modules).await?;
    Ok((View(program), profile))
}

pub async fn handler(
    session: &mut Session,
    caller: ExtensionId,
    source: &str,
) -> Result<(Handler, Profile), Error> {
    let modules = vec![
        module("pank/facts", FACTS),
        module("pank/actions", ACTIONS),
        module("extension", source),
        module("pank_entry", UPDATE),
    ];
    let (program, profile) = compile(session, modules).await?;
    Ok((Handler { caller, program }, profile))
}

pub async fn render(view: &mut View, facts: Facts) -> Result<String, Error> {
    let call = crate::Call::Render(facts);
    invoke(&mut view.0, &call, 0).await
}

pub struct Scope<'a, Permission> {
    caller: &'a ExtensionId,
    permission: &'a Permission,
    cancellation: &'a watch::Receiver<bool>,
}

pub async fn dispatch<P>(
    scope: &Scope<'_, P>,
    effect: Effect,
    execute: impl AsyncFnOnce(&Scope<'_, P>, Effect) -> Result<(), Error>,
) -> Result<(), Error>
where
    P: AsyncFn(&ExtensionId, &Effect) -> Result<(), Error>,
{
    let mut stop = scope.cancellation.clone();
    tokio::select! {
        biased;
        _ = stop.wait_for(|cancelled| *cancelled) => return Err(Error::Cancelled),
        permission = (scope.permission)(scope.caller, &effect) => permission?,
    }
    tokio::select! {
        biased;
        _ = stop.wait_for(|cancelled| *cancelled) => Err(Error::Cancelled),
        result = execute(scope, effect) => result,
    }
}

pub async fn handle<P>(
    handler: &mut Handler,
    event: Event,
    cancellation: &watch::Receiver<bool>,
    permission: &P,
    execute: impl AsyncFnOnce(&Scope<'_, P>, Effect) -> Result<(), Error>,
) -> Result<(), Error>
where
    P: AsyncFn(&ExtensionId, &Effect) -> Result<(), Error>,
{
    let scope = Scope {
        caller: &handler.caller,
        permission,
        cancellation,
    };
    let call = crate::Call::Update(event);
    let effect = invoke(&mut handler.program, &call, 0).await?;
    dispatch(&scope, effect, execute).await
}

const STATUS: &str = include_str!("../../../extensions/src/pank/status.gleam");
const STATUS_ENTRY: &str = "import statusline
import pank/status
pub fn render(data:status.Status) -> status.Rows {statusline.render(data)}";

pub struct Statusline(Program);

pub async fn statusline(session: &mut Session, source: &str) -> Result<Statusline, Error> {
    let modules = vec![
        module("pank/facts", FACTS),
        module("pank/status", STATUS),
        module("statusline", source),
        module("pank_entry", STATUS_ENTRY),
    ];
    let (program, _) = compile(session, modules).await?;
    let statusline = Statusline(program);
    Ok(statusline)
}

pub async fn rows(
    view: &mut Statusline,
    data: crate::domain::Status,
) -> Result<crate::domain::Rows, Error> {
    let data = Box::new(data);
    let call = crate::Call::Status(data);
    invoke(&mut view.0, &call, 0).await
}
