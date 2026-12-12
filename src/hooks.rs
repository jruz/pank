use std::{io, path, time::Duration};
use steel::{rvals::SteelVal, steel_vm::engine::Engine};
use tokio::{sync::oneshot, task, time};

pub const PREVIEW: &str = include_str!("../extensions/preview.scm");
pub const STOP: &str = include_str!("../extensions/stop.scm");
pub const TOOLS: &str = include_str!("../extensions/tools.scm");

// The caller owns the sender. Dropping the request (Ctrl+C) also interrupts
// the worker, instead of leaving Scheme running behind the next turn.
async fn evaluate(
    source: Vec<String>,
    function: &'static str,
    args: Vec<SteelVal>,
    cancelled: oneshot::Receiver<()>,
) -> Result<Option<String>, &'static str> {
    let mut engine = Engine::new_sandboxed();
    crate::runtime::register_json(&mut engine);
    let control = engine.get_thread_state_controller();
    let mut worker = task::spawn_blocking(move || {
        for script in source {
            let Ok(_values) = engine.run(script) else {
                return Err("cannot evaluate extension");
            };
        }
        let result = engine.call_function_by_name_with_args(function, args);
        let Ok(value) = result else {
            return Err("extension call failed");
        };
        if matches!(value, SteelVal::BoolV(false)) {
            Ok(None)
        } else if let SteelVal::StringV(text) = value
            && text.len() <= 0x0001_0000
        {
            let notice = text.to_string();
            let message = Some(notice);
            Ok(message)
        } else {
            Err("expected #f or a string of at most 65536 bytes")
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
        Ok(text) => text,
        Err(error) => {
            if error.kind() != io::ErrorKind::NotFound {
                return Err("cannot read extension");
            }
            bundled.to_owned()
        }
    };
    invoke_source(vec![source], function, args).await
}

pub async fn policy(
    path: Option<&path::Path>,
    bundled: &'static str,
    function: &'static str,
    args: &[&str],
) -> Result<Option<String>, &'static str> {
    let mut source = vec![bundled.to_owned()];
    if let Some(file) = path {
        match tokio::fs::read_to_string(file).await {
            Ok(text) if text != bundled => {
                source.push(text);
            }
            Ok(_) => {}
            Err(error) => {
                if error.kind() != io::ErrorKind::NotFound {
                    return Err("cannot read extension");
                }
            }
        }
    }
    invoke_source(source, function, args).await
}

pub async fn bundled_stop(args: &[&str]) -> Result<Option<String>, &'static str> {
    let source = STOP.to_owned();
    invoke_source(vec![source], "on-stop", args).await
}

async fn invoke_source(
    source: Vec<String>,
    function: &'static str,
    args: &[&str],
) -> Result<Option<String>, &'static str> {
    let values = args
        .iter()
        .map(|arg| {
            let text = (*arg).to_owned();
            let value = text.into();
            SteelVal::StringV(value)
        })
        .collect();
    execute(source, function, values).await
}

pub async fn code(source: String, files: Vec<Option<String>>) -> Result<String, &'static str> {
    let values = files
        .into_iter()
        .map(|file| match file {
            Some(text) => {
                let value = text.into();
                SteelVal::StringV(value)
            }
            None => SteelVal::BoolV(false),
        })
        .collect();
    execute(vec![source], "run", values)
        .await?
        .ok_or("run must return a string")
}

async fn execute(
    source: Vec<String>,
    function: &'static str,
    values: Vec<SteelVal>,
) -> Result<Option<String>, &'static str> {
    let (guard, cancelled) = oneshot::channel();
    let task = evaluate(source, function, values, cancelled);
    let result = tokio::spawn(task).await;
    drop(guard);
    let Ok(value) = result else {
        return Err("extension task failed");
    };
    value
}
