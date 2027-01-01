use crate::{config, watch};
use pank_gleam::{
    self as gleam,
    contracts::{self, Contract, Feature, scenario},
};
use serde::de::DeserializeOwned;
use std::{io, path};
use tokio::sync::{mpsc, oneshot, watch as channel};

type Query<I, O> = (I, oneshot::Sender<Result<O, gleam::Error>>);

#[derive(Default)]
struct Frame<O> {
    error: Option<String>,
    private: bool,
    rejection: Option<String>,
    scenarios: std::sync::Arc<scenario::Catalog>,
    value: O,
}

pub struct View<I, O> {
    input: channel::Sender<Option<(I, bool)>>,
    output: channel::Receiver<Frame<O>>,
    queries: mpsc::Sender<Query<I, O>>,
}

pub enum Source {
    Bundled(&'static str),
    Commands(path::PathBuf),
    Discovered(path::PathBuf, &'static str),
    Selected(path::PathBuf),
}

async fn compile<I, O>(
    session: &mut gleam::Session,
    source: &Source,
    contract: &'static Contract<I, O>,
) -> Result<Feature<I, O>, gleam::Error> {
    let local;
    let code = match source {
        Source::Commands(root) => {
            let code =
                crate::modules::read_gleam(root, crate::modules::Extension::Commands).await?;
            let imports = config::registrations(root, "commands.gleam").await?;
            return contracts::load_with_imports(session, contract, &code, &imports).await;
        }
        Source::Selected(path) => {
            local = tokio::fs::read_to_string(path).await?;
            local.as_str()
        }
        Source::Discovered(path, bundled) => match config::optional(path).await? {
            Some(text) => {
                local = text;
                local.as_str()
            }
            None => bundled,
        },
        Source::Bundled(code) => code,
    };
    contracts::load(session, contract, code).await
}

async fn probe<I, O>(
    session: &mut gleam::Session,
    source: &Source,
    contract: &'static Contract<I, O>,
    input: &mut channel::Receiver<Option<(I, bool)>>,
) -> Result<(Feature<I, O>, Frame<O>), gleam::Error>
where
    I: Clone + Send + Sync,
    O: DeserializeOwned + Send + Sync,
{
    let mut candidate = compile(session, source, contract).await?;
    loop {
        let (data, private) = input
            .borrow_and_update()
            .clone()
            .ok_or(gleam::Error::Stopped)?;
        let sample = data.clone();
        let value = contracts::request(&mut candidate, data).await?;
        if !input.has_changed().is_ok_and(|changed| changed) {
            let scenarios = scenario::validate(&mut candidate, sample).await?;
            let frame = Frame {
                private,
                value,
                scenarios: std::sync::Arc::new(scenarios),
                error: None,
                rejection: None,
            };
            return Ok((candidate, frame));
        }
    }
}

async fn follow<I, O>(
    mut session: gleam::Session,
    source: Source,
    contract: &'static Contract<I, O>,
    mut edits: watch::Changes,
    mut input: channel::Receiver<Option<(I, bool)>>,
    output: channel::Sender<Frame<O>>,
    mut queries: mpsc::Receiver<Query<I, O>>,
) where
    I: Clone + Send + Sync,
    O: DeserializeOwned + Send + Sync,
{
    let mut view: Option<Feature<I, O>> = None;
    if let Err(_closed) = input.wait_for(Option::is_some).await {
        return;
    }
    loop {
        tokio::select! {
            biased;
            () = output.closed() => return,
            () = watch::changed(&mut edits) => {
                let result = probe(&mut session, &source, contract, &mut input).await;
                if edits.has_changed().is_ok_and(|changed| changed) {
                    continue;
                }
                match result {
                    Ok((working, frame)) => {
                        view = Some(working);
                        output.send_replace(frame);
                        continue;
                    }
                    Err(error) => {
                        let reason = error.to_string();
                        output.send_modify(|frame| frame.rejection = Some(reason));
                    }
                }
            },
            Some((data, reply)) = queries.recv() => {
                let result = if let Some(active) = view.as_mut() {
                    contracts::request(active, data).await
                } else {
                    let rejection = output.borrow().rejection.clone();
                    match rejection {
                        Some(reason) => Err(gleam::Error::Diagnostic(reason)),
                        None => Err(gleam::Error::Stopped),
                    }
                };
                if reply.send(result).is_err() {
                    tracing::debug!("View query cancelled");
                }
                continue;
            }
            change = input.changed() => if change.is_err() {return;},
        }
        let Some(active) = view.as_mut() else {
            continue;
        };
        let Some((data, private)) = input.borrow_and_update().clone() else {
            continue;
        };
        let render = contracts::request(active, data).await;
        output.send_modify(|frame| match render {
            Ok(value) => {
                frame.private = private;
                frame.value = value;
                frame.error = None;
            }
            Err(error) => {
                let cause = error.to_string();
                frame.error = Some(cause);
            }
        });
    }
}

pub fn start<I, O>(
    session: &gleam::Session,
    source: Source,
    contract: &'static Contract<I, O>,
) -> io::Result<View<I, O>>
where
    I: Clone + Send + Sync + 'static,
    O: DeserializeOwned + Default + Send + Sync + 'static,
{
    let edits = match &source {
        Source::Selected(path) | Source::Discovered(path, _) => {
            let files = std::slice::from_ref(path);
            watch::files(files)
        }
        Source::Bundled(_) => watch::files(&[]),
        Source::Commands(root) => watch::commands(root),
    }
    .map_err(io::Error::other)?;
    let (input, requests) = channel::channel(None);
    let initial = Frame::default();
    let (frames, output) = channel::channel(initial);
    let session = session.clone();
    let (queries, queue) = mpsc::channel(1);
    let task = follow(session, source, contract, edits, requests, frames, queue);
    tokio::spawn(task);
    Ok(View {
        input,
        output,
        queries,
    })
}

pub fn query<I, O>(
    view: &View<I, O>,
    data: I,
) -> impl Future<Output = Result<O, gleam::Error>> + use<I, O> {
    let queries = view.queries.clone();
    async move {
        let (reply, result) = oneshot::channel();
        let request = (data, reply);
        let permit = queries.reserve().await.map_err(io::Error::other)?;
        permit.send(request);
        result.await.map_err(io::Error::other)?
    }
}

pub fn update<I, O>(view: &View<I, O>, facts: I)
where
    I: PartialEq,
{
    update_sensitive(view, facts, false);
}

pub fn update_sensitive<I, O>(view: &View<I, O>, data: I, private: bool)
where
    I: PartialEq,
{
    let facts = (data, private);
    view.input.send_if_modified(|previous| {
        if previous.as_ref() == Some(&facts) {
            return false;
        }
        *previous = Some(facts);
        true
    });
}

pub fn error<I, O>(view: &View<I, O>, name: &str) -> Option<String> {
    let frame = view.output.borrow();
    let render = frame.error.as_ref();
    let cause = frame.rejection.as_ref().or(render)?.clone();
    drop(frame);
    Some(format!("{name} error: {cause}"))
}

pub fn ready<I, O>(view: &View<I, Option<O>>) -> bool {
    let frame = view.output.borrow();
    frame.value.is_some() && frame.error.is_none() && frame.rejection.is_none()
}

pub fn dialog<I, O>(view: &View<I, O>, private: bool) -> Option<O>
where
    O: Clone,
{
    let frame = view.output.borrow();
    (!frame.private || private).then(|| frame.value.clone())
}

pub fn value<I, O>(view: &View<I, O>) -> O
where
    O: Clone,
{
    view.output.borrow().value.clone()
}

pub async fn changed<I, O>(view: &mut View<I, O>) -> io::Result<()>
where
    I: Send + Sync,
    O: Send + Sync,
{
    view.output.changed().await.map_err(io::Error::other)
}

pub fn scenarios<I, O>(view: &View<I, O>) -> std::sync::Arc<scenario::Catalog> {
    std::sync::Arc::clone(&view.output.borrow().scenarios)
}
