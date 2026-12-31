use pank_gleam::Session;
use std::{io, path::Path, sync::OnceLock};
use tokio::process;

static SESSION: OnceLock<Session> = OnceLock::new();

fn launch(command: &mut process::Command) -> io::Result<process::Child> {
    command.arg0("pank-gleam").spawn()
}

pub fn current() -> io::Result<Session> {
    SESSION
        .get()
        .cloned()
        .ok_or_else(|| io::Error::other("Gleam worker not initialized"))
}

#[must_use]
pub fn shared(worker: &Path) -> Session {
    SESSION
        .get_or_init(|| pank_gleam::session(worker, launch))
        .clone()
}
