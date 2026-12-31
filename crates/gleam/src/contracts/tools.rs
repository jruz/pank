use super::{Contract, Request as ContractRequest};
use crate::adapters::tools::modules;
pub use crate::adapters::tools::{Event, Strategy};
use serde_json::Value as Json;
use std::marker::PhantomData;

pub const POLICY: Contract<Event, Json> = Contract {
    modules,
    request: |event| {
        let input = Box::new(event);
        ContractRequest::Tools(input)
    },
    reply: PhantomData,
};

pub const LOG: Contract<(), std::sync::Arc<crate::adapters::catalog::Catalog>> = Contract {
    modules: POLICY.modules,
    request: |()| ContractRequest::Scenarios(crate::adapters::catalog::Surface::Log),
    reply: PhantomData,
};
