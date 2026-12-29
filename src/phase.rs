use std::num::NonZeroU32;

#[derive(Clone, Debug)]
pub struct Phase(String);

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Expected a PLAN.md phase like 2 or 2.2: {0}")]
    Component(#[from] std::num::ParseIntError),
    #[error("Expected a PLAN.md phase like 2 or 2.2")]
    Invalid,
}

fn component(value: &str) -> Result<(), Error> {
    if value.starts_with(['+', '0']) {
        return Err(Error::Invalid);
    }
    value.parse::<NonZeroU32>()?;
    Ok(())
}

pub fn parse(value: &str) -> Result<Phase, Error> {
    if let Some((parent, child)) = value.split_once('.') {
        component(parent)?;
        component(child)?;
    } else {
        component(value)?;
    }
    let label = value.to_owned();
    let phase = Phase(label);
    Ok(phase)
}

#[must_use]
pub fn label(phase: Phase) -> String {
    phase.0
}
