use crate::live;
use pank_gleam::Session;
use std::{path::Path, sync::OnceLock};

static SESSION: OnceLock<Session> = OnceLock::new();

#[must_use]
pub fn shared(worker: &Path) -> Session {
    SESSION.get_or_init(|| live::session(worker)).clone()
}
