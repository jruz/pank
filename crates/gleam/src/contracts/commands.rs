use super::{Contract, Request as ContractRequest};
pub(crate) use crate::adapters::commands::Request;
pub use crate::adapters::commands::{
    Active, Arguments, CommandId, Context, Entry, ExecuteRequest, HelpSection, HelpShortcut,
    HelpView, InputDecision, Invocation, Mailbox, ModelInfo, Peer, Registry, Rejection,
    ResolvedTarget, Setting, SlashName, Subagent, Target, active_registry, active_source,
    build_registry, command_id, entries, entry_arguments, entry_help, entry_id, entry_name,
    entry_shortcut, entry_title, id_str, invocation_args, invocation_id, invocation_slash,
    invocation_target, invoke_id, invoke_slash, slash_name, slash_str,
};
use crate::adapters::commands::{command_modules, help_modules};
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
        let draft = "draft".to_owned();
        let request = (TRANSFORM.request)(draft);
        let image = ImageId(7);
        let call = Call::Request(request);
        let bytes = transport::encode_call(image, call, 0)?;
        let wire =
            b"\x81\xa6Invoke\x92\x07\x81\xa7Request\x81\xa8Commands\x81\xa9Transform\xa5draft";
        assert_eq!(bytes, wire);
        let Message::Invoke(ImageId(7), Call::Request(ContractRequest::Commands(command))) =
            rmp_serde::from_slice(wire)?
        else {
            let error = "Expected a command for image 7".into();
            return Err(error);
        };
        assert!(matches!(*command, Request::Transform(text) if text == "draft"));
        Ok(())
    }
}
