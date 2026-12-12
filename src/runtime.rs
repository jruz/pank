use serde::Deserialize as _;
use serde_json::Value;
use steel::{rvals::SteelVal, steel_vm::engine::Engine};

pub const ADAPTER: &str = include_str!("../extensions/adapter.scm");
pub const AGENT: &str = include_str!("../extensions/agent.scm");

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Invalid action from {0}")]
    Action(&'static str),
    #[error("Cannot load {0}")]
    Compile(&'static str),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

pub enum Event {
    Completed { response: Response },
    Delta { delta: String },
    Failed { response: Value },
    Failure { message: String },
    Limits { rate_limits: Value },
    Metadata,
}

#[derive(serde::Deserialize)]
pub struct Response {
    pub output: Vec<Value>,
    pub usage: Option<Value>,
}

pub struct Runtime {
    adapter: Engine,
    agent: Engine,
}

async fn load(
    directory: Option<&std::path::Path>,
    name: &'static str,
    bundled: &str,
) -> Result<Engine, Error> {
    let source = if let Some(root) = directory {
        let path = root.join(name);
        match tokio::fs::read_to_string(path).await {
            Ok(text) => text,
            Err(error) => {
                if error.kind() != std::io::ErrorKind::NotFound {
                    let failure = Error::Io(error);
                    return Err(failure);
                }
                bundled.to_owned()
            }
        }
    } else {
        bundled.to_owned()
    };
    let mut engine = Engine::new_sandboxed();
    let Ok(_values) = engine.run(source) else {
        let failure = Error::Compile(name);
        return Err(failure);
    };
    Ok(engine)
}

pub async fn runtime(directory: Option<&std::path::Path>) -> Result<Runtime, Error> {
    let adapter = load(directory, "adapter.scm", ADAPTER).await?;
    let agent = load(directory, "agent.scm", AGENT).await?;
    Ok(Runtime { adapter, agent })
}

fn call(engine: &mut Engine, name: &'static str, args: Vec<String>) -> Result<String, Error> {
    let values = args
        .into_iter()
        .map(|text| {
            let value = text.into();
            SteelVal::StringV(value)
        })
        .collect();
    let result = engine.call_function_by_name_with_args(name, values);
    let Ok(SteelVal::StringV(text)) = result else {
        let failure = Error::Action(name);
        return Err(failure);
    };
    let output = text.to_string();
    Ok(output)
}

pub fn body(
    runtime: &mut Runtime,
    provider: &crate::provider::Provider,
    instructions: &str,
    input: String,
    tools: &Value,
    key: Option<&str>,
) -> Result<Value, Error> {
    let model = serde_json::to_string(&provider.model)?;
    let effort = serde_json::to_string(&provider.effort)?;
    let prompt = serde_json::to_string(instructions)?;
    let definitions = tools.to_string();
    let cache = serde_json::to_string(&key)?;
    let args = vec![model, effort, prompt, input, definitions, cache];
    let result = call(&mut runtime.adapter, "request-body", args)?;
    let body = serde_json::from_str(&result)?;
    Ok(body)
}

pub fn event(runtime: &mut Runtime, data: &str) -> Result<Event, Error> {
    let mut raw: Value = serde_json::from_str(data)?;
    let missing = Error::Action("missing event type");
    let field = raw.get("type").ok_or(missing)?;
    let kind = String::deserialize(field)?;
    let args = vec![kind];
    let route = call(&mut runtime.adapter, "response-event", args)?;
    if route == "ignore" {
        return Ok(Event::Metadata);
    }
    let invalid = Error::Action("response-event");
    let (action, path) = route.split_once(' ').ok_or(invalid)?;
    let payload = raw.pointer_mut(path).map_or(Value::Null, Value::take);
    let event = match action {
        "text" => Event::Delta {
            delta: String::deserialize(payload)?,
        },
        "complete" => Event::Completed {
            response: Response::deserialize(payload)?,
        },
        "failed" => Event::Failed { response: payload },
        "error" => Event::Failure {
            message: String::deserialize(payload)?,
        },
        "limits" => Event::Limits {
            rate_limits: payload,
        },
        _ => {
            let failure = Error::Action("response-event");
            return Err(failure);
        }
    };
    Ok(event)
}

pub fn finished(runtime: &mut Runtime, calls: usize, messages: usize) -> Result<bool, Error> {
    let args = vec![calls.to_string(), messages.to_string()];
    let action = call(&mut runtime.agent, "after-round", args)?;
    match action.as_str() {
        "continue" => Ok(false),
        "finish" => Ok(true),
        _ => {
            let failure = Error::Action("after-round");
            Err(failure)
        }
    }
}

pub fn review(runtime: &mut Runtime) -> Result<String, Error> {
    let args = Vec::new();
    call(&mut runtime.agent, "review-instructions", args)
}
