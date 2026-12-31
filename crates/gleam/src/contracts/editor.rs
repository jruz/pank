use super::{Contract, Request as ContractRequest};
pub use crate::adapters::editor::{
    Binding, Bindings, Completion, Condition, Gesture, KeyBehavior, Mouse, MouseRule, Pointer,
    Rule, Secret, SelectionAction, Shortcut,
};
use crate::adapters::editor::{keys_modules, mouse_modules};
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
