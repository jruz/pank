use base64::Engine as _;
use std::io::{self, Write as _};

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum State {
    Clear,
    Done,
    Error,
    Idle,
    Working,
}

#[derive(Eq, PartialEq)]
pub struct Prompt(String);

#[derive(Eq, PartialEq)]
pub enum Report {
    Activity(State),
    Blocked(Prompt),
}

#[derive(Default)]
pub struct Reporter {
    last: Option<Report>,
}

pub fn report(state: State, label: String) -> io::Result<Report> {
    if label.is_empty() {
        let activity = Report::Activity(state);
        return Ok(activity);
    }
    let safe = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b' ' | b'-');
    if label.len() > 64 || label.trim().is_empty() || !label.bytes().all(safe) {
        let error = io::Error::other("Invalid Herdr prompt label");
        return Err(error);
    }
    let encoded = base64::prelude::BASE64_STANDARD.encode(label);
    let prompt = Prompt(encoded);
    let blocked = Report::Blocked(prompt);
    Ok(blocked)
}

pub fn publish(reporter: &mut Reporter, report: Report) -> io::Result<()> {
    if reporter.last.as_ref() != Some(&report) {
        write(&report)?;
        reporter.last = Some(report);
    }
    Ok(())
}

pub fn activity(state: State) -> &'static str {
    match state {
        State::Clear => "clear",
        State::Done => "done",
        State::Error => "error",
        State::Idle => "idle",
        State::Working => "working",
    }
}

pub fn clear() -> io::Result<()> {
    if crate::config::herdr() {
        let clear = Report::Activity(State::Clear);
        write(&clear)?;
    }
    Ok(())
}

fn write(report: &Report) -> io::Result<()> {
    let mut output = io::stdout().lock();
    match report {
        Report::Activity(state) => {
            let name = activity(*state);
            write!(output, "\x1b]7501;state={name}:app=pank\x1b\\")?;
        }
        Report::Blocked(Prompt(label)) => {
            write!(
                output,
                "\x1b]7501;state=blocked:kind=question:msg={label}:app=pank\x1b\\"
            )?;
        }
    }
    output.flush()
}
