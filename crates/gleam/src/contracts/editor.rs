use super::{Contract, Request as ContractRequest};
pub use crate::adapters::editor::*;
use std::marker::PhantomData;
use std::sync::Arc;

pub const KEYS: Contract<(), Arc<Bindings>> = Contract {
    modules: keys_modules,
    request: |()| ContractRequest::Keys,
    reply: PhantomData,
};

pub const MOUSE: Contract<(), Option<Arc<Mouse>>> = Contract {
    modules: mouse_modules,
    request: |()| ContractRequest::Mouse,
    reply: PhantomData,
};
