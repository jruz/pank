use super::{Contract, Request as ContractRequest};
pub use crate::adapters::layout::*;
use std::marker::PhantomData;

pub const VIEW: Contract<Viewport, Option<Layout>> = Contract {
    modules,
    request: ContractRequest::Layout,
    reply: PhantomData,
};
