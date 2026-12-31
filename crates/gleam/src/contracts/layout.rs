use super::{Contract, Request as ContractRequest};
use crate::adapters::layout::modules;
pub use crate::adapters::layout::{Block, Height, Layout, Size, Viewport};
use std::marker::PhantomData;

pub const VIEW: Contract<Viewport, Option<Layout>> = Contract {
    modules,
    request: ContractRequest::Layout,
    reply: PhantomData,
};
