mod boundary;
mod check;
mod compiler;
mod lower;
mod run;

use codespan_reporting::files::{Files, SimpleFile};
use gleam_core::version::COMPILER_VERSION;
use nix::sys::resource::{Resource, setrlimit};
use pank_gleam::{Call, Entry, Module, Output, Profile};
use run::{Program, Value};
use serde::Deserialize;
use std::io::{self, BufRead, Write};
use std::{rc::Rc, time::Instant};

fn diagnostic(error: run::Error, modules: &[Module]) -> String {
    let Some(module) = modules
        .iter()
        .find(|module| error.module.as_deref() == Some(&module.name))
    else {
        return error.message;
    };
    let file = SimpleFile::new(&module.name, &module.source);
    match file.location((), error.start as usize) {
        Ok(loc) => format!(
            "{}.gleam:{}:{}: {}",
            module.name, loc.line_number, loc.column_number, error.message
        ),
        Err(cause) => format!(
            "{}.gleam byte {}: {} ({cause})",
            module.name, error.start, error.message
        ),
    }
}

fn output(value: Value) -> Result<Output, String> {
    let result = match value {
        Value::Boolean(flag) => Output::Bool(flag),
        Value::Nil => Output::Nil,
        Value::Text(text) => {
            let text = text.to_string();
            Output::String(text)
        }
        Value::Integer(number) => Output::Int(number),
        Value::Float(number) if number.is_finite() => Output::Float(number),
        _ => {
            let message = "Expected a scalar result".into();
            return Err(message);
        }
    };
    Ok(result)
}

fn evaluate(program: &Program, modules: &[Module], entry: Entry) -> Result<Output, String> {
    let name = (entry.module.into(), entry.function.into());
    let function = program
        .get(&name)
        .filter(|function| function.entry)
        .ok_or_else(|| {
            format!(
                "Expected a public zero-argument function: {}.{}",
                name.0, name.1
            )
        })?;
    let frame = Vec::new();
    let value =
        run::evaluate(program, function, frame).map_err(|error| diagnostic(error, modules))?;
    output(value).map_err(|message| {
        let error = run::fault(message, function.start);
        let error = run::in_module(error, &function.module);
        diagnostic(error, modules)
    })
}

fn reply(message: impl serde::Serialize) -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    serde_json::to_writer(&mut stdout, &message)?;
    writeln!(stdout)?;
    stdout.flush()
}

type ResultWorker = Result<(), Box<dyn std::error::Error>>;

fn compile() -> ResultWorker {
    let start = Instant::now();
    let mut compiler = compiler::new();
    let mut prelude = start.elapsed();
    for line in io::stdin().lock().lines() {
        let modules: Vec<Module> = serde_json::from_str(&line?)?;
        let mut profile = Profile {
            prelude: std::mem::take(&mut prelude),
            ..Profile::default()
        };
        match compiler::compile(&mut compiler, &modules, &mut profile) {
            Ok(program) => {
                let report: Result<_, String> = Ok(profile);
                reply(report)?;
                let functions: Vec<_> = program.into_iter().collect();
                reply((COMPILER_VERSION, modules, functions))?;
            }
            Err(error) => {
                let report: Result<Profile, _> = Err(error);
                reply(report)?;
            }
        }
    }
    Ok(())
}

fn main() -> ResultWorker {
    setrlimit(Resource::RLIMIT_CORE, 0, 0)?;
    let limit = 256 * 1024 * 1024;
    setrlimit(Resource::RLIMIT_AS, limit, limit)?;
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "compile")
    {
        return compile();
    }
    let mut lines = io::stdin().lock().lines();
    let request = lines.next().ok_or("Missing Gleam program")??;
    let (program, modules) = load(&request)?;
    drop(request);
    let ready: Result<(), String> = Ok(());
    reply(ready)?;
    for line in lines {
        let entry = serde_json::from_str(&line?)?;
        let start = Instant::now();
        match entry {
            Call::Evaluate(entry) => {
                let result = evaluate(&program, &modules, entry);
                let response = result.map(|output| (output, start.elapsed()));
                reply(response)?;
            }
            Call::Render(data) => {
                let view = boundary::render(&program, &modules, data);
                reply(view)?;
            }
            Call::Update(event) => {
                let effect = boundary::update(&program, &modules, event);
                reply(effect)?;
            }
        }
    }
    Ok(())
}

fn load(request: &str) -> Result<(Program, Vec<Module>), Box<dyn std::error::Error>> {
    type Image = (String, Vec<Module>, Vec<(run::Name, Rc<run::Function>)>);
    let mut decoder = serde_json::Deserializer::from_str(request);
    decoder.disable_recursion_limit();
    let (version, modules, functions) = Image::deserialize(&mut decoder)?;
    decoder.end()?;
    if version != COMPILER_VERSION {
        let error = "Gleam compiler version changed".into();
        return Err(error);
    }
    Ok((functions.into_iter().collect(), modules))
}
