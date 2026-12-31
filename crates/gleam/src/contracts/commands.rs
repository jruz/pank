use super::{Contract, Request as ContractRequest};
pub use crate::adapters::commands::*;
use std::marker::PhantomData;
use std::sync::Arc;

fn wrap(request: Request) -> ContractRequest {
    let boxed = Box::new(request);
    ContractRequest::Commands(boxed)
}

pub const REGISTRY: Contract<(), Option<Arc<Active>>> = Contract {
    modules: command_modules,
    request: |()| wrap(Request::Registry),
    reply: PhantomData,
};

pub const TRANSFORM: Contract<String, InputDecision> = Contract {
    modules: command_modules,
    request: |draft| {
        let req = Request::Transform(draft);
        wrap(req)
    },
    reply: PhantomData,
};

pub const EXECUTE: Contract<ExecuteRequest, String> = Contract {
    modules: command_modules,
    request: |req| {
        let boxed = Box::new(req);
        let call = Request::Execute(boxed);
        wrap(call)
    },
    reply: PhantomData,
};

pub const SUBAGENTS: Contract<Vec<Subagent>, String> = Contract {
    modules: command_modules,
    request: |agents| {
        let call = Request::Subagents(agents);
        wrap(call)
    },
    reply: PhantomData,
};

pub const HELP: Contract<(), Option<Arc<HelpView>>> = Contract {
    modules: help_modules,
    request: |()| wrap(Request::Help),
    reply: PhantomData,
};

#[cfg(test)]
mod tests {
    use super::{Request, TRANSFORM};
    use crate::{
        protocol::{Call, ImageId, Message},
        request::Request as ContractRequest,
        transport,
    };

    #[test]
    fn typed_transform_keeps_worker_wire_format() -> Result<(), Box<dyn std::error::Error>> {
        let request = (TRANSFORM.request)("draft".to_owned());
        let bytes = transport::encode_call(ImageId(7), Call::Request(request), 0)?;
        let wire =
            b"\x81\xa6Invoke\x92\x07\x81\xa7Request\x81\xa8Commands\x81\xa9Transform\xa5draft";
        assert_eq!(bytes, wire);
        let Message::Invoke(ImageId(7), Call::Request(ContractRequest::Commands(command))) =
            rmp_serde::from_slice(wire)?
        else {
            return Err("Expected a command for image 7".into());
        };
        assert!(matches!(*command, Request::Transform(text) if text == "draft"));
        Ok(())
    }
}
