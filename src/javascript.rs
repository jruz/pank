use futures_util::{StreamExt as _, stream};
use rquickjs::{
    CatchResultExt as _, Context, Ctx, Exception, Function, IntoJs as _, Object, Promise, Runtime,
};
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{Arc, Weak},
    time::Duration,
};
use tokio::{
    sync::{mpsc, watch},
    time::{self, Instant},
};

const LIMIT: Duration = Duration::from_secs(2);
const CALLS: usize = 8;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("execution exceeded 2 seconds")]
    Deadline,
    #[error(transparent)]
    Engine(#[from] rquickjs::Error),
    #[error("{0}")]
    Script(String),
    #[error(transparent)]
    Worker(#[from] tokio::task::JoinError),
}

#[derive(Clone)]
pub enum Tool {
    Extension(String),
    Read,
    Shell,
}

pub enum Output {
    Shell(serde_json::Value),
    Text(String),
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
    remaining: usize,
    replies: mpsc::UnboundedReceiver<Reply>,
    requests: mpsc::UnboundedSender<Request>,
}

struct Pending<'js> {
    reject: Function<'js>,
    resolve: Function<'js>,
}

type Queue<'js> = Rc<RefCell<Vec<Option<Pending<'js>>>>>;

pub async fn run<R, F>(
    source: String,
    files: Vec<Option<String>>,
    paths: Vec<String>,
    enabled: Vec<Tool>,
    invoke: R,
) -> Result<String, Error>
where
    R: Fn(Tool, String) -> F + Send + Sync,
    F: Future<Output = Result<Output, String>> + Send,
{
    let caller = Arc::new(());
    let active = Arc::downgrade(&caller);
    let deadline = Some(Instant::now() + LIMIT);
    let (clock, timer) = watch::channel(deadline);
    let (requests, incoming) = mpsc::unbounded_channel();
    let (outgoing, replies) = mpsc::unbounded_channel();
    let supplied = paths.len();
    let bridge = Bridge {
        enabled,
        remaining: CALLS.saturating_sub(supplied),
        replies,
        requests,
    };
    let mut worker = tokio::task::spawn_blocking(move || {
        let interrupt = clock.subscribe();
        let runtime = runtime(active, interrupt)?;
        let context = Context::full(&runtime)?;
        let result = context.with(|ctx| {
            execute(&ctx, source, files, paths, bridge, &clock)
                .catch(&ctx)
                .map_err(|error| diagnostic(&error))
        });
        let end = *clock.borrow();
        if expired(end) {
            return Err(Error::Deadline);
        }
        result
    });
    let service = serve(incoming, outgoing, invoke);
    tokio::select! {
        result = &mut worker => result?,
        () = service => worker.await?,
        () = timeout(timer) => Err(Error::Deadline),
    }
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
    incoming: mpsc::UnboundedReceiver<Request>,
    outgoing: mpsc::UnboundedSender<Reply>,
    invoke: R,
) where
    R: Fn(Tool, String) -> F + Send + Sync,
    F: Future<Output = Result<Output, String>> + Send,
{
    let requests = stream::unfold(incoming, |mut input| async move {
        let request = input.recv().await?;
        Some((request, input))
    });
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
        .buffer_unordered(CALLS);
    tokio::pin!(replies);
    while let Some(reply) = replies.next().await {
        if let Err(closed) = outgoing.send(reply) {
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

fn method<'js>(
    engine: &Ctx<'js>,
    calls: &Queue<'js>,
    requests: mpsc::UnboundedSender<Request>,
    remaining: usize,
    tool: Tool,
) -> rquickjs::Result<Function<'js>> {
    let pending = Rc::downgrade(calls);
    let submit = move |ctx: Ctx<'js>, arguments: String| {
        let closed = || Exception::throw_message(&ctx, "tool channel closed");
        let queue = pending.upgrade().ok_or_else(closed)?;
        let index = queue.borrow().len();
        if index >= remaining || arguments.len() > 0x0001_0000 {
            let error = Exception::throw_message(
                &ctx,
                "expected up to eight tool calls including paths and 65536 argument bytes",
            );
            return Err(error);
        }
        let (promise, resolve, reject) = ctx.promise()?;
        let request = Request {
            arguments,
            index,
            tool: tool.clone(),
        };
        requests.send(request).map_err(|error| {
            let reason = error.to_string();
            Exception::throw_message(&ctx, &reason)
        })?;
        let entry = Some(Pending { reject, resolve });
        queue.borrow_mut().push(entry);
        Ok(promise)
    };
    let context = engine.clone();
    let send = Function::new(context, submit)?;
    let factory: Function<'_> =
        engine.eval("send => async query => send(JSON.stringify(query))")?;
    factory.call((send,))
}

fn tools<'js>(
    ctx: &Ctx<'js>,
    queue: &Queue<'js>,
    bridge: &Bridge,
) -> rquickjs::Result<Object<'js>> {
    let api: Object<'_> = ctx.eval("Object.create(null)")?;
    for tool in &bridge.enabled {
        let requests = bridge.requests.clone();
        let method_tool = tool.clone();
        let call = method(ctx, queue, requests, bridge.remaining, method_tool)?;
        match tool {
            Tool::Extension(name) => {
                let key = name.as_str();
                api.set(key, call)?;
            }
            Tool::Read => api.set("read", call)?,
            Tool::Shell => {
                let alias = call.clone();
                api.set("shell", alias)?;
                api.set("bash", call)?;
            }
        }
    }
    Ok(api)
}

fn execute(
    ctx: &Ctx<'_>,
    source: String,
    files: Vec<Option<String>>,
    paths: Vec<String>,
    bridge: Bridge,
    clock: &watch::Sender<Option<Instant>>,
) -> rquickjs::Result<String> {
    let queue = Queue::default();
    let api = tools(ctx, &queue, &bridge)?;
    let constructor: Function<'_> = ctx.eval("(async function(){}).constructor")?;
    let run: Function<'_> = constructor.call(("files", "paths", "tools", source))?;
    let inputs = files
        .into_iter()
        .map(|file| match file {
            Some(text) => text.into_js(ctx),
            None => rquickjs::Null.into_js(ctx),
        })
        .collect::<rquickjs::Result<Vec<_>>>()?;
    let result: Promise<'_> = run.call((inputs, paths, api))?;
    finish(ctx, &result, &queue, bridge.replies, clock)
}

fn finish<'js>(
    ctx: &Ctx<'js>,
    result: &Promise<'js>,
    queue: &Queue<'js>,
    mut replies: mpsc::UnboundedReceiver<Reply>,
    clock: &watch::Sender<Option<Instant>>,
) -> rquickjs::Result<String> {
    loop {
        let state = result.finish();
        if !matches!(state, Err(rquickjs::Error::WouldBlock))
            || queue.borrow().iter().all(Option::is_none)
        {
            return state;
        }
        let deadline = clock
            .send_replace(None)
            .ok_or(rquickjs::Error::WouldBlock)?;
        let now = Instant::now();
        let remaining = deadline.saturating_duration_since(now);
        let reply = replies.blocking_recv().ok_or(rquickjs::Error::WouldBlock)?;
        let resumed = Some(Instant::now() + remaining);
        clock.send_replace(resumed);
        let pending = queue
            .borrow_mut()
            .get_mut(reply.index)
            .and_then(Option::take)
            .ok_or(rquickjs::Error::WouldBlock)?;
        match reply.result {
            Ok(Output::Text(text)) => pending.resolve.call::<_, ()>((text,))?,
            Ok(Output::Shell(value)) => {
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

fn diagnostic(error: &rquickjs::CaughtError<'_>) -> Error {
    let mut message = error.to_string();
    let end = message.floor_char_boundary(4096);
    message.truncate(end);
    Error::Script(message)
}
