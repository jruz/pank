pub mod status;
use crate::{Call, Error, Module, Program, Session, boundary, run, schema, worker};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::marker::PhantomData;

#[derive(Serialize, Deserialize)]
pub(crate) enum Request {
    Status(Box<status::Status>),
}

pub(super) fn answer(
    program: &run::Program,
    modules: &[Module],
    request: Request,
) -> Result<(), Box<dyn std::error::Error>> {
    match request {
        Request::Status(status) => {
            let result = status::render(program, modules, &status);
            worker::answer(result)
        }
    }
}

pub(super) fn validate(module: &gleam_core::ast::TypedModule) -> Result<(), String> {
    match module.name.as_str() {
        "pank/status" => status::validate(module),
        "pank/facts" => boundary::validate_facts(module),
        "pank/actions" => {
            schema::variants(
                module,
                "Event",
                &[
                    (
                        "Selected",
                        &[
                            "provider: pank/facts.ProviderId",
                            "model: pank/facts.ModelId",
                        ],
                    ),
                    ("Resized", &["width: pank/facts.Columns"]),
                ],
            )?;
            schema::variants(
                module,
                "Effect",
                &[
                    (
                        "Select",
                        &[
                            "provider: pank/facts.ProviderId",
                            "model: pank/facts.ModelId",
                        ],
                    ),
                    ("Shell", &["command: String"]),
                ],
            )
        }
        _ => Ok(()),
    }
}

pub struct Contract<I, O> {
    modules: fn(&str) -> Vec<Module>,
    request: fn(I) -> Request,
    reply: PhantomData<fn() -> O>,
}

pub struct Feature<I: 'static, O: 'static> {
    program: Program,
    contract: &'static Contract<I, O>,
}

pub async fn load<I, O>(
    session: &mut Session,
    contract: &'static Contract<I, O>,
    source: &str,
) -> Result<Feature<I, O>, Error> {
    let modules = (contract.modules)(source);
    let (program, _) = crate::compile(session, modules).await?;
    Ok(Feature { program, contract })
}

pub async fn request<I, O: DeserializeOwned>(
    feature: &mut Feature<I, O>,
    input: I,
) -> Result<O, Error> {
    let request = (feature.contract.request)(input);
    let call = Call::Request(request);
    crate::invoke(&mut feature.program, call, 0).await
}
