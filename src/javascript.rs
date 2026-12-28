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
    sync::mpsc,
    time::{self, Instant},
};

const LIMIT: Duration = Duration::from_secs(2);
const READS: usize = 8;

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

struct Request {
    arguments: String,
    index: usize,
}

struct Reply {
    index: usize,
    result: Result<String, String>,
}

struct Bridge {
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
    read: R,
) -> Result<String, Error>
where
    R: Fn(String) -> F + Send + Sync,
    F: Future<Output = Result<String, String>> + Send,
{
    let caller = Arc::new(());
    let active = Arc::downgrade(&caller);
    let deadline = Instant::now() + LIMIT;
    let (requests, incoming) = mpsc::unbounded_channel();
    let (outgoing, replies) = mpsc::unbounded_channel();
    let supplied = paths.len();
    let bridge = Bridge {
        requests,
        replies,
        remaining: READS.saturating_sub(supplied),
    };
    let mut worker = tokio::task::spawn_blocking(move || {
        let runtime = runtime(active, deadline)?;
        let context = Context::full(&runtime)?;
        let result = context.with(|ctx| {
            execute(&ctx, source, files, paths, bridge)
                .catch(&ctx)
                .map_err(|error| diagnostic(&error))
        });
        if Instant::now() >= deadline {
            return Err(Error::Deadline);
        }
        result
    });
    let service = serve(incoming, outgoing, read);
    let evaluation = async {
        tokio::select! {
            result = &mut worker => result?,
            () = service => worker.await?,
        }
    };
    let Ok(result) = time::timeout_at(deadline, evaluation).await else {
        return Err(Error::Deadline);
    };
    result
}

async fn serve<R, F>(
    incoming: mpsc::UnboundedReceiver<Request>,
    outgoing: mpsc::UnboundedSender<Reply>,
    read: R,
) where
    R: Fn(String) -> F + Send + Sync,
    F: Future<Output = Result<String, String>> + Send,
{
    let requests = stream::unfold(incoming, |mut input| async move {
        let request = input.recv().await?;
        Some((request, input))
    });
    let replies = requests
        .map(|request| {
            let task = read(request.arguments);
            async move {
                Reply {
                    index: request.index,
                    result: task.await,
                }
            }
        })
        .buffer_unordered(READS);
    tokio::pin!(replies);
    while let Some(reply) = replies.next().await {
        if let Err(closed) = outgoing.send(reply) {
            tracing::debug!(%closed, "JavaScript finished before read delivery");
            break;
        }
    }
}

fn runtime(active: Weak<()>, deadline: Instant) -> Result<Runtime, Error> {
    let runtime = Runtime::new()?;
    runtime.set_memory_limit(32 * 1024 * 1024);
    runtime.set_max_stack_size(512 * 1024);
    let interrupt = move || active.strong_count() == 0 || Instant::now() >= deadline;
    let handler: rquickjs::runtime::InterruptHandler = Box::new(interrupt);
    let handler = Some(handler);
    runtime.set_interrupt_handler(handler);
    Ok(runtime)
}

fn tools<'js>(
    engine: &Ctx<'js>,
    calls: &Queue<'js>,
    requests: mpsc::UnboundedSender<Request>,
    remaining: usize,
) -> rquickjs::Result<Object<'js>> {
    let pending = Rc::downgrade(calls);
    let submit = move |ctx: Ctx<'js>, arguments: String| {
        let closed = || Exception::throw_message(&ctx, "read channel closed");
        let queue = pending.upgrade().ok_or_else(closed)?;
        let index = queue.borrow().len();
        if index >= remaining || arguments.len() > 0x0001_0000 {
            let error = Exception::throw_message(
                &ctx,
                "expected up to eight reads and 65536 argument bytes",
            );
            return Err(error);
        }
        let (promise, resolve, reject) = ctx.promise()?;
        let request = Request { arguments, index };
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
        engine.eval("send => ({read: async query => send(JSON.stringify(query))})")?;
    factory.call((send,))
}

fn execute(
    ctx: &Ctx<'_>,
    source: String,
    files: Vec<Option<String>>,
    paths: Vec<String>,
    bridge: Bridge,
) -> rquickjs::Result<String> {
    let queue = Queue::default();
    let api = tools(ctx, &queue, bridge.requests, bridge.remaining)?;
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
    finish(ctx, &result, &queue, bridge.replies)
}

fn finish<'js>(
    ctx: &Ctx<'js>,
    result: &Promise<'js>,
    queue: &Queue<'js>,
    mut replies: mpsc::UnboundedReceiver<Reply>,
) -> rquickjs::Result<String> {
    loop {
        let state = result.finish();
        if !matches!(state, Err(rquickjs::Error::WouldBlock))
            || queue.borrow().iter().all(Option::is_none)
        {
            return state;
        }
        let reply = replies.blocking_recv().ok_or(rquickjs::Error::WouldBlock)?;
        let pending = queue
            .borrow_mut()
            .get_mut(reply.index)
            .and_then(Option::take)
            .ok_or(rquickjs::Error::WouldBlock)?;
        match reply.result {
            Ok(text) => pending.resolve.call::<_, ()>((text,))?,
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
