mod check;
mod lower;
mod run;

use codespan_reporting::files::{Files, SimpleFile};
use nix::sys::resource::{Resource, setrlimit};
use pank_gleam::{Entry, Module, Output};
use run::{Program, Value};
use std::io::{self, BufRead, Write};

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
    let value = run::evaluate(program, function).map_err(|error| diagnostic(error, modules))?;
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

fn main() -> Result<(), Box<dyn std::error::Error>> {
    setrlimit(Resource::RLIMIT_CORE, 0, 0)?;
    let limit = 256 * 1024 * 1024;
    setrlimit(Resource::RLIMIT_AS, limit, limit)?;
    let mut lines = io::stdin().lock().lines();
    let request = lines.next().ok_or("Missing Gleam modules")??;
    let modules: Vec<Module> = serde_json::from_str(&request)?;
    let compiled = check::check(&modules)
        .and_then(|typed| lower::lower(&typed).map_err(|error| diagnostic(error, &modules)));
    let program = match compiled {
        Ok(program) => program,
        Err(error) => {
            let response: Result<(), String> = Err(error);
            return reply(response).map_err(Into::into);
        }
    };
    let ready: Result<(), String> = Ok(());
    reply(ready)?;
    for line in lines {
        let entry = serde_json::from_str(&line?)?;
        let result = evaluate(&program, &modules, entry);
        reply(result)?;
    }
    Ok(())
}
