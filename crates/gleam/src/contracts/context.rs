use super::{Contract, Request as ContractRequest};
pub(crate) use crate::adapters::context::Input;
use crate::adapters::context::modules;
pub use crate::adapters::context::{
    Card, Change, Counts, Decision, Entry, Event, Heading, Listing, Match, Occupancy, Overlay,
    Panel, Report, SOURCE, Session, Span, Speaker, Step, Worker,
};
use std::marker::PhantomData;

pub const POLICY: Contract<Event, Decision> = Contract {
    modules,
    request: |event| {
        let input = Input::Policy(event);
        let boxed = Box::new(input);
        ContractRequest::Context(boxed)
    },
    reply: PhantomData,
};

pub const VIEW: Contract<Overlay, Panel> = Contract {
    modules,
    request: |data| {
        let input = Input::View(data);
        let boxed = Box::new(input);
        ContractRequest::Context(boxed)
    },
    reply: PhantomData,
};
