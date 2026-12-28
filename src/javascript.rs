use crate::code_budget::Preview;
use crate::images::{self, Report};
use crate::{javascript_yield as yielding, script_catalog};
use futures_util::{StreamExt as _, stream};
use rquickjs::{
    CatchResultExt as _, Context, Ctx, Exception, Function, IntoJs as _, Object, Promise, Runtime,
};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    rc::Rc,
    sync::{Arc, Weak},
    time::Duration,
};
use tokio::{
    sync::{Mutex, mpsc, oneshot, watch},
    task::JoinHandle,
    time::{self, Instant},
};

const CAPTURE_BYTES: usize = 16 * 1024 * 1024;
const ARGUMENT_BYTES: usize = 2 * 1024 * 1024;
const PARALLELISM: usize = 8;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Four scripts already paused; resume or stop one first")]
    Capacity,
    #[error("execution exceeded {0:?} of JavaScript time")]
    Deadline(Duration),
    #[error(transparent)]
    Engine(#[from] rquickjs::Error),
    #[error(transparent)]
    Identity(#[from] getrandom::Error),
    #[error("{0}")]
    Script(String),
    #[error("Unknown or consumed JavaScript handle")]
    Unknown,
    #[error(transparent)]
    Worker(#[from] tokio::task::JoinError),
}

pub type Tool = script_catalog::Tool;

pub enum Output {
    Json(serde_json::Value),
    Text(String),
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Control {
    Resume(String),
    Stop(String),
}

#[derive(Clone, Debug, Default)]
pub struct Scripts(Arc<Mutex<BTreeMap<String, Suspended>>>);

#[derive(Debug)]
struct Suspended {
    execution: Execution,
    resume: oneshot::Sender<()>,
}

#[derive(Debug)]
struct Execution {
    _caller: Arc<()>,
    incoming: mpsc::Receiver<Request>,
    limit: Duration,
    outgoing: mpsc::Sender<Reply>,
    pauses: mpsc::Receiver<yielding::Pause>,
    preview: Preview,
    timer: watch::Receiver<Option<Instant>>,
    worker: JoinHandle<Result<Report, Error>>,
}

pub struct Access<R> {
    pub enabled: Vec<Tool>,
    pub invoke: R,
    pub scripts: Option<Scripts>,
    pub store: crate::javascript_store::Store,
}

struct Request {
    arguments: String,
    index: usize,
    tool: Tool,
}

struct Reply {
    index: usize,
    result: Result<Output, String>,
}

struct Bridge {
    enabled: Vec<Tool>,
    pauses: mpsc::Sender<yielding::Pause>,
    replies: mpsc::Receiver<Reply>,
    requests: mpsc::Sender<Request>,
}

struct Pending<'js> {
    reject: Function<'js>,
    resolve: Function<'js>,
}

type Queue<'js> = Rc<RefCell<[Option<Pending<'js>>; PARALLELISM]>>;

pub async fn run<R, F>(
    source: String,
    limit: Duration,
    files: Vec<Option<serde_json::Value>>,
    paths: Vec<String>,
    preview: Preview,
    access: Access<R>,
) -> Result<Report, Error>
where
    R: Fn(Tool, String) -> F + Send + Sync,
    F: Future<Output = Result<Output, String>> + Send,
{
    let caller = Arc::new(());
    let active = Arc::downgrade(&caller);
    let deadline = Some(Instant::now() + limit);
    let (clock, timer) = watch::channel(deadline);
    let (requests, incoming) = mpsc::channel(PARALLELISM);
    let (outgoing, replies) = mpsc::channel(PARALLELISM);
    let Access {
        enabled,
        store,
        scripts,
        invoke,
    } = access;
    let session = scripts.is_some();
    let (pauses, checkpoints) = mpsc::channel(1);
    let bridge = Bridge {
        enabled,
        pauses,
        replies,
        requests,
    };
    let worker = tokio::task::spawn_blocking(move || {
        let interrupt = clock.subscribe();
        let runtime = runtime(active, interrupt)?;
        let context = Context::full(&runtime)?;
        let result = context.with(|ctx| {
            crate::javascript_store::install(&ctx, store)?;
            let checkpoint = Rc::<yielding::Checkpoint<'_>>::default();
            if session {
                yielding::install(&ctx, &checkpoint)?;
            }
            let buffer = Rc::clone(&checkpoint.output);
            let helper = helper(&ctx, buffer);
            let result = helper.and_then(|helper| {
                execute(&helper, source, files, paths, bridge, &clock, &checkpoint)
            });
            let result = result.catch(&ctx);
            let report = checkpoint.output.take();
            match result {
                Ok(()) => Ok(report),
                Err(error) => {
                    let failure = diagnostic(&error, &report.text);
                    Err(failure)
                }
            }
        });
        let end = *clock.borrow();
        if expired(end) {
            let failure = Error::Deadline(limit);
            return Err(failure);
        }
        result
    });
    let execution = Execution {
        _caller: caller,
        incoming,
        limit,
        outgoing,
        pauses: checkpoints,
        preview,
        timer,
        worker,
    };
    let owner = scripts.as_ref();
    drive(execution, owner, invoke).await
}

fn expired(deadline: Option<Instant>) -> bool {
    deadline.is_some_and(|end| Instant::now() >= end)
}

async fn timeout(mut timer: watch::Receiver<Option<Instant>>) {
    loop {
        let deadline = *timer.borrow_and_update();
        let changed = match deadline {
            Some(end) => {
                let changed = timer.changed();
                match time::timeout_at(end, changed).await {
                    Ok(event) => event,
                    Err(elapsed) => {
                        tracing::debug!(%elapsed, "JavaScript deadline");
                        return;
                    }
                }
            }
            None => timer.changed().await,
        };
        if let Err(closed) = changed {
            tracing::trace!(%closed, "JavaScript clock stopped");
            return std::future::pending().await;
        }
    }
}

async fn serve<R, F>(
    incoming: &mut mpsc::Receiver<Request>,
    outgoing: &mpsc::Sender<Reply>,
    invoke: R,
) where
    R: Fn(Tool, String) -> F + Send + Sync,
    F: Future<Output = Result<Output, String>> + Send,
{
    let requests = stream::poll_fn(|ctx| incoming.poll_recv(ctx));
    let replies = requests
        .map(|request| {
            let task = invoke(request.tool, request.arguments);
            async move {
                Reply {
                    index: request.index,
                    result: task.await,
                }
            }
        })
        .buffer_unordered(PARALLELISM);
    tokio::pin!(replies);
    while let Some(reply) = replies.next().await {
        if let Err(closed) = outgoing.send(reply).await {
            tracing::debug!(%closed, "JavaScript finished before tool delivery");
            break;
        }
    }
}

fn runtime(active: Weak<()>, timer: watch::Receiver<Option<Instant>>) -> Result<Runtime, Error> {
    let runtime = Runtime::new()?;
    runtime.set_memory_limit(32 * 1024 * 1024);
    runtime.set_max_stack_size(512 * 1024);
    let interrupt = move || {
        let end = *timer.borrow();
        active.strong_count() == 0 || expired(end)
    };
    let handler: rquickjs::runtime::InterruptHandler = Box::new(interrupt);
    let handler = Some(handler);
    runtime.set_interrupt_handler(handler);
    Ok(runtime)
}

fn helper<'js>(engine: &Ctx<'js>, output: Rc<RefCell<Report>>) -> rquickjs::Result<Object<'js>> {
    let attachments = Rc::clone(&output);
    let attach = move |ctx: Ctx<'js>, mime: String, data: String| {
        let mut report = attachments.borrow_mut();
        images::attach(&mut report, &mime, data).map_err(|error| {
            let message = error.to_string();
            Exception::throw_message(&ctx, &message)
        })
    };
    let image_context = engine.clone();
    let image = Function::new(image_context, attach)?;
    let captured = std::cell::Cell::new(0);
    let emit = move |ctx: Ctx<'js>, line: String| {
        let text = &mut output.borrow_mut().text;
        let separator = if text.is_empty() { "" } else { "\n" };
        let size = captured.get() + separator.len() + line.len();
        if size > CAPTURE_BYTES {
            let error = Exception::throw_message(&ctx, "JavaScript output exceeds 16 MiB");
            return Err(error);
        }
        captured.set(size);
        text.push_str(separator);
        text.push_str(&line);
        Ok(())
    };
    let context = engine.clone();
    let sink = Function::new(context, emit)?;
    let init: Function<'_> = engine.eval(include_str!("javascript.js"))?;
    init.call((PARALLELISM, sink, image))
}

fn method<'js>(
    factory: &Function<'js>,
    calls: &Queue<'js>,
    requests: mpsc::Sender<Request>,
    tool: Tool,
) -> rquickjs::Result<Function<'js>> {
    let pending = Rc::downgrade(calls);
    let submit = move |ctx: Ctx<'js>, arguments: String| {
        let closed = || Exception::throw_message(&ctx, "tool channel closed");
        let queue = pending.upgrade().ok_or_else(closed)?;
        if arguments.len() > ARGUMENT_BYTES {
            let error = Exception::throw_message(&ctx, "Tool arguments exceed 2 MiB");
            return Err(error);
        }
        let (promise, resolve, reject) = ctx.promise()?;
        let mut slots = queue.borrow_mut();
        let (index, slot) = slots
            .iter_mut()
            .enumerate()
            .find(|(_, entry)| entry.is_none())
            .ok_or_else(closed)?;
        let request = Request {
            arguments,
            index,
            tool: tool.clone(),
        };
        requests.try_send(request).map_err(|error| {
            let reason = error.to_string();
            Exception::throw_message(&ctx, &reason)
        })?;
        *slot = Some(Pending { reject, resolve });
        Ok(promise)
    };
    let context = factory.ctx().clone();
    let send = Function::new(context, submit)?;
    factory.call((send,))
}

fn tools<'js>(
    helper: &Object<'js>,
    queue: &Queue<'js>,
    bridge: &Bridge,
) -> rquickjs::Result<Object<'js>> {
    let factory = helper.get("method")?;
    let api: Object<'_> = helper.ctx().eval("Object.create(null)")?;
    for tool in &bridge.enabled {
        let requests = bridge.requests.clone();
        let method_tool = tool.clone();
        let call = method(&factory, queue, requests, method_tool)?;
        let key = tool.name.as_str();
        api.set(key, call)?;
    }
    let ctx = helper.ctx();
    script_catalog::install(ctx, &bridge.enabled)?;
    Ok(api)
}

fn execute<'js>(
    helper: &Object<'js>,
    source: String,
    files: Vec<Option<serde_json::Value>>,
    paths: Vec<String>,
    bridge: Bridge,
    clock: &watch::Sender<Option<Instant>>,
    checkpoint: &yielding::Checkpoint<'js>,
) -> rquickjs::Result<()> {
    let ctx = helper.ctx();
    let evaluate: Function<'_> = helper.get("evaluate")?;
    let queue = Queue::default();
    let api = tools(helper, &queue, &bridge)?;
    let constructor: Function<'_> = ctx.eval("(async function(){}).constructor")?;
    let run: Function<'_> = constructor.call(("files", "paths", "tools", source))?;
    let inputs = files
        .into_iter()
        .map(|file| match file {
            Some(serde_json::Value::String(text)) => text.into_js(ctx),
            Some(value) => {
                let raw = value.to_string();
                ctx.json_parse(raw)
            }
            None => rquickjs::Null.into_js(ctx),
        })
        .collect::<rquickjs::Result<Vec<_>>>()?;
    let result: Promise<'_> = evaluate.call((run, inputs, paths, api))?;
    finish(ctx, &result, &queue, bridge, clock, checkpoint)
}

fn finish<'js>(
    ctx: &Ctx<'js>,
    result: &Promise<'js>,
    queue: &Queue<'js>,
    mut bridge: Bridge,
    clock: &watch::Sender<Option<Instant>>,
    checkpoint: &yielding::Checkpoint<'js>,
) -> rquickjs::Result<()> {
    loop {
        let state = result.finish();
        if !matches!(state, Err(rquickjs::Error::WouldBlock)) {
            return state;
        }
        let now = Instant::now();
        let deadline = clock
            .send_replace(None)
            .ok_or(rquickjs::Error::WouldBlock)?;
        let remaining = deadline.saturating_duration_since(now);
        if remaining.is_zero() {
            let expired = Some(deadline);
            clock.send_replace(expired);
            return Err(rquickjs::Error::WouldBlock);
        }
        if queue.borrow().iter().all(Option::is_none) {
            let resolve = checkpoint
                .resolve
                .take()
                .ok_or(rquickjs::Error::WouldBlock)?;
            let output = checkpoint.output.take();
            checkpoint.output.borrow_mut().bytes = output.bytes;
            yielding::suspend(&bridge.pauses, output)?;
            let resumed = Some(Instant::now() + remaining);
            clock.send_replace(resumed);
            resolve.call::<_, ()>(())?;
            continue;
        }
        let reply = bridge
            .replies
            .blocking_recv()
            .ok_or(rquickjs::Error::WouldBlock)?;
        let resumed = Some(Instant::now() + remaining);
        clock.send_replace(resumed);
        let pending = queue
            .borrow_mut()
            .get_mut(reply.index)
            .and_then(Option::take)
            .ok_or(rquickjs::Error::WouldBlock)?;
        match reply.result {
            Ok(Output::Text(text)) => pending.resolve.call::<_, ()>((text,))?,
            Ok(Output::Json(value)) => {
                let raw = value.to_string();
                let object = ctx.json_parse(raw)?;
                pending.resolve.call::<_, ()>((object,))?;
            }
            Err(message) => {
                let context = ctx.clone();
                let error = Exception::from_message(context, &message)?;
                pending.reject.call::<_, ()>((error,))?;
            }
        }
    }
}

fn diagnostic(error: &rquickjs::CaughtError<'_>, output: &str) -> Error {
    let mut message = error.to_string();
    let end = message.floor_char_boundary(4096);
    message.truncate(end);
    if !output.is_empty() {
        message.push('\n');
        message.push_str(output);
    }
    Error::Script(message)
}

pub async fn close(scripts: &Scripts) {
    let mut entries = scripts.0.lock().await;
    let paused = std::mem::take(&mut *entries);
    drop(entries);
    for script in paused.into_values() {
        drop(script.resume);
        if let Err(error) = script.execution.worker.await {
            tracing::error!(%error, "JavaScript shutdown failed");
        }
    }
}

pub async fn control<R, F>(
    scripts: Option<&Scripts>,
    control: Control,
    preview: &mut Preview,
    invoke: R,
) -> Result<Report, Error>
where
    R: Fn(Tool, String) -> F + Send + Sync,
    F: Future<Output = Result<Output, String>> + Send,
{
    let (Control::Resume(handle) | Control::Stop(handle)) = &control;
    let owner = scripts.ok_or(Error::Unknown)?;
    let script = owner.0.lock().await.remove(handle).ok_or(Error::Unknown)?;
    *preview = script.execution.preview;
    if matches!(control, Control::Stop(_)) {
        drop(script.resume);
        if let Err(error) = script.execution.worker.await? {
            tracing::debug!(%error, "JavaScript stopped");
        }
        let message = "Stopped JavaScript".to_owned();
        let report = images::plain(message);
        return Ok(report);
    }
    script.resume.send(()).map_err(|()| Error::Unknown)?;
    drive(script.execution, scripts, invoke).await
}

async fn drive<R, F>(
    mut execution: Execution,
    scripts: Option<&Scripts>,
    invoke: R,
) -> Result<Report, Error>
where
    R: Fn(Tool, String) -> F + Send + Sync,
    F: Future<Output = Result<Output, String>> + Send,
{
    let pause = {
        let service = serve(&mut execution.incoming, &execution.outgoing, invoke);
        let timer = execution.timer.clone();
        tokio::select! {
            result = &mut execution.worker => return result?,
            () = service => return execution.worker.await?,
            () = timeout(timer) => return Err(Error::Deadline(execution.limit)),
            Some(pause) = execution.pauses.recv() => pause,
        }
    };
    let handle = crate::identity::create()?;
    let mut report = pause.output;
    report.text = format!("Yielded {handle}\n{}", report.text);
    let owner = scripts.ok_or(Error::Unknown)?;
    let mut paused = owner.0.lock().await;
    if paused.len() >= 4 {
        return Err(Error::Capacity);
    }
    let script = Suspended {
        execution,
        resume: pause.resume,
    };
    paused.insert(handle, script);
    drop(paused);
    Ok(report)
}
