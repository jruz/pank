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

impl Reporter {
    pub fn publish(&mut self, state: State) -> io::Result<()> {
        if self.last != Some(state) {
            state.write()?;
            self.last = Some(state);
        }
        Ok(())
    }
}

impl State {
    pub fn write(self) -> io::Result<()> {
        if std::env::var_os("HC_TERMINAL_ID").is_none() {
            return Ok(());
        }
        let name = match self {
            Self::Clear => "clear",
            Self::Done => "done",
            Self::Error => "error",
            Self::Idle => "idle",
            Self::Working => "working",
        };
        let mut output = io::stdout().lock();
        write!(output, "\x1b]7501;state={name}:app=pank\x1b\\")?;
        output.flush()
    }
}
