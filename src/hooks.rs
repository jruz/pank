use crate::{
    capabilities::{api, json},
    config::{self, Script},
    diagnostics,
    modules::{self, Extension},
    watchdog,
};
use std::path;
use steel::{rvals::SteelVal, steel_vm::engine::Engine};
use tracing::Instrument as _;

const RESULT_LIMIT: usize = 0x0001_0000;

pub struct Session {
    engine: Engine,
    scripts: Vec<Script>,
}

#[derive(Default)]
pub struct Reserve {
    activity: crate::hook_activity::Activity,
    session: tokio::sync::Mutex<Option<Session>>,
}

type Answer = Result<Option<String>, &'static str>;

enum Program {
    Codemode(String),
    Extension(Vec<Script>),
}

pub const fn activity(reserve: &Reserve) -> &crate::hook_activity::Activity {
    &reserve.activity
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
) -> Answer {
    let Ok(()) = load(program, engine) else {
        return Err("cannot evaluate extension");
    };
    apply(engine, function, args)
}

fn apply(engine: &mut Engine, function: &'static str, args: Vec<SteelVal>) -> Answer {
    let limit = match function {
        "job-command" | "job-feedback" | "job-complete" | "session-index-page" => {
            let input = args
                .iter()
                .map(|arg| {
                    if let SteelVal::StringV(value) = arg {
                        value.len()
                    } else {
                        0
                    }
                })
                .sum::<usize>();
            RESULT_LIMIT + 2 * input
        }
        _ => RESULT_LIMIT,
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
        && text.len() <= limit
    {
        let notice = text.to_string();
        let message = Some(notice);
        Ok(message)
    } else if limit == RESULT_LIMIT {
        Err("expected #f or a string of at most 65536 bytes")
    } else {
        Err("expected #f or a string within the extension result limit")
    }
}

fn stopped(error: &watchdog::Error) -> &'static str {
    tracing::error!(%error);
    if matches!(error, watchdog::Error::Timeout) {
        return "extension timed out";
    }
    "extension worker failed"
}

async fn sources(
    path: Option<&path::Path>,
    extension: Extension,
    operation: &'static str,
) -> Result<Vec<Script>, &'static str> {
    modules::module(extension, path).await.map_err(|error| {
        tracing::error!(%error);
        let reason = "cannot read extension";
        let name = modules::file(extension);
        diagnostics::extension(name, operation, reason);
        reason
    })
}

async fn start(scripts: Vec<Script>) -> Result<Session, &'static str> {
    let sources = scripts.clone();
    let program = Program::Extension(sources);
    let mut engine = engine(&program);
    let control = engine.get_thread_state_controller();
    let span = tracing::Span::current();
    let work = move || {
        span.in_scope(|| {
            let loaded = load(program, &mut engine);
            (engine, loaded)
        })
    };
    let (ready, loaded) = watchdog::run(control, work)
        .await
        .map_err(|error| stopped(&error))?;
    loaded.map_err(|error| {
        tracing::error!(%error);
        "cannot evaluate extension"
    })?;
    Ok(Session {
        engine: ready,
        scripts,
    })
}

pub async fn open(
    reserve: &Reserve,
    path: Option<&path::Path>,
    extension: Extension,
) -> Result<Session, &'static str> {
    let scripts = sources(path, extension, "load").await?;
    let idle = reserve.session.lock().await.take();
    if let Some(session) = idle
        && session.scripts == scripts
    {
        return Ok(session);
    }
    let name = modules::file(extension);
    let span = tracing::error_span!("policy", extension = name);
    let started = start(scripts).instrument(span).await;
    if let Err(reason) = started {
        diagnostics::extension(name, "load", reason);
    }
    started
}

pub async fn keep(reserve: &Reserve, session: Session) {
    *reserve.session.lock().await = Some(session);
}

pub async fn ask(
    session: Session,
    function: &'static str,
    calls: Vec<Vec<String>>,
) -> Result<(Session, Vec<Answer>), &'static str> {
    let Session {
        mut engine,
        scripts,
    } = session;
    let bundled_lifecycle = calls.len() == 1
        && matches!(function, "lifecycle-command" | "lifecycle-result")
        && matches!(scripts.as_slice(), [Script::Embedded(text)] if text == modules::source(Extension::Lifecycle));
    let control = engine.get_thread_state_controller();
    let span = tracing::Span::current();
    let work = move || {
        span.in_scope(|| {
            let mut answers = Vec::new();
            for call in calls {
                let args = call
                    .into_iter()
                    .map(Into::into)
                    .map(SteelVal::StringV)
                    .collect();
                let answer = apply(&mut engine, function, args);
                if let Err(reason) = answer {
                    diagnostics::handler(function, reason);
                }
                answers.push(answer);
            }
            (engine, answers)
        })
    };
    let (returned, answers) = if bundled_lifecycle {
        work()
    } else {
        watchdog::run(control, work).await.map_err(|error| {
            let reason = stopped(&error);
            diagnostics::handler(function, reason);
            reason
        })?
    };
    let settled = Session {
        engine: returned,
        scripts,
    };
    Ok((settled, answers))
}

pub async fn policy(
    path: Option<&path::Path>,
    extension: Extension,
    function: &'static str,
    args: &[&str],
) -> Result<Option<String>, &'static str> {
    let name = modules::file(extension);
    let scripts = sources(path, extension, function).await?;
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
    let mut engine = engine(&program);
    let control = engine.get_thread_state_controller();
    let span = tracing::Span::current();
    let work = move || span.in_scope(|| call(program, &mut engine, function, values));
    let result = watchdog::run(control, work).await;
    let outcome = result.map_err(|error| stopped(&error)).flatten();
    if let Err(reason) = outcome {
        diagnostics::handler(function, reason);
    }
    outcome
}
