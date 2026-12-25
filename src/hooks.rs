use crate::{
    capabilities::{api, json},
    config::{self, Script},
    diagnostics,
    modules::{self, Extension},
};
use std::{path, time::Duration};
use steel::{rvals::SteelVal, steel_vm::engine::Engine};
use tokio::{sync::oneshot, task, time};
use tracing::Instrument as _;

const LIMIT: Duration = Duration::from_secs(2);
const RESULT_LIMIT: usize = 0x0001_0000;

enum Program {
    Codemode(String),
    Extension(Vec<Script>),
}

fn load(program: Program, engine: &mut Engine) -> std::io::Result<()> {
    match program {
        Program::Codemode(source) => {
            json::register(engine);
            let script = config::embedded(&source);
            config::evaluate(engine, script)
        }
        Program::Extension(scripts) => {
            api::prepare(engine)?;
            for script in scripts {
                config::evaluate(engine, script)?;
            }
            Ok(())
        }
    }
}

fn engine(program: &Program) -> Engine {
    match program {
        Program::Extension(scripts) if modules::customized(scripts) => Engine::new(),
        Program::Codemode(_) | Program::Extension(_) => Engine::new_sandboxed(),
    }
}

fn call(
    program: Program,
    engine: &mut Engine,
    function: &'static str,
    args: Vec<SteelVal>,
) -> Result<Option<String>, &'static str> {
    let Ok(()) = load(program, engine) else {
        return Err("cannot evaluate extension");
    };
    let value = engine
        .call_function_by_name_with_args(function, args)
        .map_err(|error| {
            diagnostics::script(function, None, &error);
            "extension call failed"
        })?;
    if matches!(value, SteelVal::BoolV(false)) {
        Ok(None)
    } else if let SteelVal::StringV(text) = value
        && text.len() <= RESULT_LIMIT
    {
        let notice = text.to_string();
        let message = Some(notice);
        Ok(message)
    } else {
        Err("expected #f or a string of at most 65536 bytes")
    }
}

fn failed_task(error: &task::JoinError) -> &'static str {
    tracing::error!(%error);
    "extension task failed"
}

// The caller owns the sender. Dropping the request (Ctrl+C) also interrupts
// the worker, instead of leaving Scheme running behind the next turn.
async fn evaluate(
    program: Program,
    function: &'static str,
    args: Vec<SteelVal>,
    cancelled: oneshot::Receiver<()>,
) -> Result<Option<String>, &'static str> {
    let mut engine = engine(&program);
    let control = engine.get_thread_state_controller();
    let span = tracing::Span::current();
    let mut worker =
        task::spawn_blocking(move || span.in_scope(|| call(program, &mut engine, function, args)));
    tokio::select! {
        result = &mut worker => match result {
            Ok(value) => value,
            Err(_) => Err("extension worker failed"),
        },
        _cancel = cancelled => {
            control.interrupt();
            Err("extension cancelled")
        },
        () = time::sleep(LIMIT) => {
            control.interrupt();
            Err("extension timed out")
        },
    }
}

pub async fn policy(
    path: Option<&path::Path>,
    extension: Extension,
    function: &'static str,
    args: &[&str],
) -> Result<Option<String>, &'static str> {
    let name = modules::file(extension);
    let scripts = match modules::module(extension, path).await {
        Ok(scripts) => scripts,
        Err(error) => {
            tracing::error!(%error);
            let reason = "cannot read extension";
            diagnostics::extension(name, function, reason);
            return Err(reason);
        }
    };
    let span = tracing::error_span!("policy", extension = name);
    invoke(scripts, function, args).instrument(span).await
}

pub async fn invoke(
    scripts: Vec<Script>,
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
    let program = Program::Extension(scripts);
    execute(program, function, values).await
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
    let program = Program::Codemode(source);
    let span = tracing::error_span!("codemode", extension = "codemode");
    execute(program, "run", values)
        .instrument(span)
        .await?
        .ok_or("run must return a string")
}

async fn execute(
    program: Program,
    function: &'static str,
    values: Vec<SteelVal>,
) -> Result<Option<String>, &'static str> {
    let (guard, cancelled) = oneshot::channel();
    let task = evaluate(program, function, values, cancelled);
    let traced = task.in_current_span();
    let result = tokio::spawn(traced).await;
    drop(guard);
    let outcome = result.map_err(|error| failed_task(&error)).flatten();
    if let Err(reason) = outcome {
        diagnostics::handler(function, reason);
    }
    outcome
}
