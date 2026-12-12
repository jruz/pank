use std::{io, path, time::Duration};
use steel::{rvals::SteelVal, steel_vm::engine::Engine};
use tokio::{sync::oneshot, task, time};

pub const PREVIEW: &str = include_str!("../extensions/preview.scm");
pub const STOP: &str = include_str!("../extensions/stop.scm");
pub const TOOLS: &str = include_str!("../extensions/tools.scm");

// The caller owns the sender. Dropping the request (Ctrl+C) also interrupts
// the worker, instead of leaving Scheme running behind the next turn.
async fn evaluate(
    source: String,
    function: &'static str,
    args: Vec<SteelVal>,
    cancelled: oneshot::Receiver<()>,
) -> Result<Option<String>, &'static str> {
    let mut engine = Engine::new_sandboxed();
    let control = engine.get_thread_state_controller();
    let mut worker = task::spawn_blocking(move || {
        let Ok(_values) = engine.run(source) else {
            return Err("cannot evaluate extension");
        };
        match engine.call_function_by_name_with_args(function, args) {
            Ok(SteelVal::BoolV(false)) => Ok(None),
            Ok(SteelVal::StringV(value)) if value.len() <= 0x0001_0000 => {
                Ok(Some(value.to_string()))
            }
            Ok(_) => Err("expected #f or a string of at most 65536 bytes"),
            Err(_) => Err("extension call failed"),
        }
    });
    let limit = Duration::from_secs(2);
    tokio::select! {
        result = &mut worker => match result {
            Ok(value) => value,
            Err(_) => Err("extension worker failed"),
        },
        _cancel = cancelled => {
            control.interrupt();
            Err("extension cancelled")
        },
        () = time::sleep(limit) => {
            control.interrupt();
            Err("extension timed out")
        },
    }
}

pub async fn invoke(
    path: &path::Path,
    bundled: &'static str,
    function: &'static str,
    args: &[&str],
) -> Result<Option<String>, &'static str> {
    let source = match tokio::fs::read_to_string(path).await {
        Ok(value) => value,
        Err(error) if error.kind() == io::ErrorKind::NotFound => bundled.to_owned(),
        Err(_) => return Err("cannot read extension"),
    };
    invoke_source(source, function, args).await
}

pub async fn bundled_stop(args: &[&str]) -> Result<Option<String>, &'static str> {
    let source = STOP.to_owned();
    invoke_source(source, "on-stop", args).await
}

async fn invoke_source(
    source: String,
    function: &'static str,
    args: &[&str],
) -> Result<Option<String>, &'static str> {
    let values = args
        .iter()
        .map(|arg| SteelVal::StringV((*arg).to_owned().into()))
        .collect();
    execute(source, function, values).await
}

pub async fn code(source: String, files: Vec<Option<String>>) -> Result<String, &'static str> {
    let values = files
        .into_iter()
        .map(|file| match file {
            Some(text) => SteelVal::StringV(text.into()),
            None => SteelVal::BoolV(false),
        })
        .collect();
    execute(source, "run", values)
        .await?
        .ok_or("run must return a string")
}

async fn execute(
    source: String,
    function: &'static str,
    values: Vec<SteelVal>,
) -> Result<Option<String>, &'static str> {
    let (guard, cancelled) = oneshot::channel();
    let task = evaluate(source, function, values, cancelled);
    let result = tokio::spawn(task).await;
    drop(guard);
    match result {
        Ok(value) => value,
        Err(_) => Err("extension task failed"),
    }
}
