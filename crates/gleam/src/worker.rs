use crate::{Call, Entry, Message, Module, Output, Profile, boundary, compiler, run};
use codespan_reporting::files::{Files, SimpleFile};
use gleam_core::version::COMPILER_VERSION;
use nix::sys::resource::{Resource, setrlimit};
use run::{Program, Value};
use serde::Deserialize;
use std::io::{self, BufRead, Write};
use std::{collections::HashMap, rc::Rc, time::Instant};

pub fn diagnostic(error: run::Error, modules: &[Module]) -> String {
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

pub fn answer(value: impl serde::Serialize) -> ResultWorker {
    let bytes = rmp_serde::to_vec(&value)?;
    let size = bytes.len();
    let size = u32::try_from(size)?.to_be_bytes();
    let mut output = io::stdout().lock();
    output.write_all(&size)?;
    output.write_all(&bytes)?;
    output.flush()?;
    Ok(())
}

pub fn worker() -> ResultWorker {
    setrlimit(Resource::RLIMIT_CORE, 0, 0)?;
    let limit = 256 * 1024 * 1024;
    setrlimit(Resource::RLIMIT_AS, limit, limit)?;
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "compile")
    {
        return compile();
    }
    let mut input = io::stdin().lock();
    let mut images = HashMap::new();
    while !input.fill_buf()?.is_empty() {
        let message: Message = rmp_serde::from_read(&mut input)?;
        match message {
            Message::Load(id) => {
                let mut request = String::new();
                input.read_line(&mut request)?;
                let image = load(&request)?;
                images.insert(id, image);
                let ready: Result<(), String> = Ok(());
                reply(ready)?;
            }
            Message::Release(id) => {
                images.remove(&id);
            }
            Message::Invoke(id, entry) => {
                let (program, modules) = images.get(&id).ok_or("Gleam image not loaded")?;
                execute(program, modules, entry)?;
            }
        }
    }
    Ok(())
}

fn execute(program: &Program, modules: &[Module], entry: Call) -> ResultWorker {
    match entry {
        Call::Evaluate(entry) => {
            let start = Instant::now();
            let result = evaluate(program, modules, entry);
            let response = result.map(|output| (output, start.elapsed()));
            answer(response)
        }
        Call::Render(data) => {
            let view = boundary::render(program, modules, data);
            answer(view)
        }
        Call::Request(data) => crate::contracts::answer(program, modules, data),
        Call::Update(event) => {
            let effect = boundary::update(program, modules, event);
            answer(effect)
        }
    }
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
