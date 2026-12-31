use crate::live;
use pank_gleam::Session;
use std::{path::Path, sync::OnceLock};

static SESSION: OnceLock<Session> = OnceLock::new();

pub fn current() -> std::io::Result<Session> {
    SESSION
        .get()
        .cloned()
        .ok_or_else(|| std::io::Error::other("Gleam worker not initialized"))
}

#[must_use]
pub fn shared(worker: &Path) -> Session {
    SESSION.get_or_init(|| live::session(worker)).clone()
}
