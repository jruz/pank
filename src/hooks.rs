use crate::{
    capabilities::{api, json},
    config::{self, Script},
    modules::{self, Extension},
};
use std::{path, time::Duration};
use steel::{rvals::SteelVal, steel_vm::engine::Engine};
use tokio::{sync::oneshot, task, time};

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
    let mut worker = task::spawn_blocking(move || {
        let Ok(()) = load(program, &mut engine) else {
            return Err("cannot evaluate extension");
        };
        let result = engine.call_function_by_name_with_args(function, args);
        let Ok(value) = result else {
            return Err("extension call failed");
        };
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
    });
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
    let scripts = match modules::module(extension, path).await {
        Ok(scripts) => scripts,
        Err(error) => {
            tracing::error!(%error);
            return Err("cannot read extension");
        }
    };
    invoke(scripts, function, args).await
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
    execute(program, "run", values)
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
    let result = tokio::spawn(task).await;
    drop(guard);
    let Ok(value) = result else {
        return Err("extension task failed");
    };
    value
}
