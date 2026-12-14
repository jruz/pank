use std::io::{self, Write as _};

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum State {
    Clear,
    Done,
    Error,
    Idle,
    Working,
}

#[derive(Default)]
pub struct Reporter {
    last: Option<State>,
}

pub fn publish(reporter: &mut Reporter, state: State) -> io::Result<()> {
    if reporter.last != Some(state) {
        write(state)?;
        reporter.last = Some(state);
    }
    Ok(())
}

pub fn write(state: State) -> io::Result<()> {
    if crate::config::herdr() {
        let name = match state {
            State::Clear => "clear",
            State::Done => "done",
            State::Error => "error",
            State::Idle => "idle",
            State::Working => "working",
        };
        let mut output = io::stdout().lock();
        write!(output, "\x1b]7501;state={name}:app=pank\x1b\\")?;
        output.flush()?;
    }
    Ok(())
}
