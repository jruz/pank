use crate::{domain, primitives::Entry, request::Request};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) struct ImageId(pub(crate) u64);

#[derive(Serialize, Deserialize)]
pub(crate) enum Message {
    Load(ImageId),
    Release(ImageId),
    Invoke(ImageId, Call),
}

#[derive(Serialize, Deserialize)]
pub(crate) enum Call {
    Evaluate(Entry),
    Render(domain::Facts),
    Request(Request),
    Update(domain::Event),
}
