use std::num::NonZeroU32;

#[derive(Clone, Debug)]
pub struct Phase(String);

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Expected a PLAN.md phase like 2 or 2.2: {0}")]
    Component(#[from] std::num::ParseIntError),
    #[error("Expected a PLAN.md phase like 2 or 2.2")]
    Invalid,
    #[error("Expected exactly one '## Phase {0}: ...' section in PLAN.md")]
    Section(String),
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

pub fn section(plan: &str, phase: Phase) -> Result<String, Error> {
    let prefix = format!("## Phase {}:", phase.0);
    let missing = Error::Section(phase.0);
    let mut lines = plan.lines();
    let Some(title) = lines.find(|line| line.starts_with(&prefix)) else {
        return Err(missing);
    };
    if lines.clone().any(|line| line.starts_with(&prefix)) {
        return Err(missing);
    }
    let content = lines.take_while(|line| !line.starts_with("## ") && !line.starts_with("# "));
    let scope = std::iter::once(title)
        .chain(content)
        .collect::<Vec<_>>()
        .join("\n");
    let trimmed = scope.trim_end().to_owned();
    Ok(trimmed)
}

#[must_use]
pub fn label(phase: Phase) -> String {
    phase.0
}
