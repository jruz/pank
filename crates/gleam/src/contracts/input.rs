use super::{Contract, Request as ContractRequest};
use crate::adapters::input::modules;
pub use crate::adapters::input::{
    Account, Action, Choice, Command, Dialog, Facts, Key, Menu, Panel, Preset, Rows, Selection,
    Span, View,
};
use std::marker::PhantomData;
use std::sync::Arc;

pub const VIEW: Contract<Facts, Arc<View>> = Contract {
    modules,
    request: |facts| {
        let data = Box::new(facts);
        ContractRequest::Input(data)
    },
    reply: PhantomData,
};
