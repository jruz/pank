use rquickjs::{CatchResultExt as _, Context, Ctx, Function, IntoJs as _, Runtime};
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::time::{self, Instant};

const LIMIT: Duration = Duration::from_secs(2);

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

pub async fn run(
    source: String,
    files: Vec<Option<String>>,
    paths: Vec<String>,
) -> Result<String, Error> {
    let caller = Arc::new(());
    let active = Arc::downgrade(&caller);
    let deadline = Instant::now() + LIMIT;
    let worker = tokio::task::spawn_blocking(move || {
        let runtime = runtime(active, deadline)?;
        let context = Context::full(&runtime)?;
        let result = context.with(|ctx| {
            execute(&ctx, source, files, paths)
                .catch(&ctx)
                .map_err(|error| diagnostic(&error))
        });
        if Instant::now() >= deadline {
            return Err(Error::Deadline);
        }
        result
    });
    let Ok(result) = time::timeout_at(deadline, worker).await else {
        return Err(Error::Deadline);
    };
    result?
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

fn execute(
    ctx: &Ctx<'_>,
    source: String,
    files: Vec<Option<String>>,
    paths: Vec<String>,
) -> rquickjs::Result<String> {
    let constructor: Function<'_> = ctx.globals().get("Function")?;
    let run: Function<'_> = constructor.call(("files", "paths", source))?;
    let inputs = files
        .into_iter()
        .map(|file| match file {
            Some(text) => text.into_js(ctx),
            None => rquickjs::Null.into_js(ctx),
        })
        .collect::<rquickjs::Result<Vec<_>>>()?;
    run.call((inputs, paths))
}

fn diagnostic(error: &rquickjs::CaughtError<'_>) -> Error {
    let mut message = error.to_string();
    let end = message.floor_char_boundary(4096);
    message.truncate(end);
    Error::Script(message)
}
