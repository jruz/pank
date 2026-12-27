use crate::{pause::Pause, retry::Retry};

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Delay {
    Paused(Pause),
    Retrying(Retry),
}

#[must_use]
pub const fn pause(delay: &Delay) -> Option<&Pause> {
    match delay {
        Delay::Paused(pause) => Some(pause),
        Delay::Retrying(_) => None,
    }
}

#[must_use]
pub const fn retry(delay: &Delay) -> Option<&Retry> {
    match delay {
        Delay::Paused(_) => None,
        Delay::Retrying(retry) => Some(retry),
    }
}
