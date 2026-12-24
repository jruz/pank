const CODEX: &str = "codex";
const OPENAI: &str = "openai";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Backend {
    Codex,
    OpenAi,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("provider must be codex or openai")]
    Backend,
    #[error("invalid reasoning effort")]
    Effort,
    #[error("expected provider/model:level")]
    Preset,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Provider {
    pub backend: Backend,
    pub effort: ThinkingLevel,
    pub model: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ThinkingLevel(String);

#[must_use]
pub fn thinking_text(level: &ThinkingLevel) -> &str {
    &level.0
}

pub fn thinking(value: &str) -> Result<ThinkingLevel, Error> {
    if value.is_empty()
        || !value
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
    {
        return Err(Error::Effort);
    }
    let value = value.to_owned();
    let level = ThinkingLevel(value);
    Ok(level)
}

#[must_use]
pub fn identifier(provider: &Provider) -> &'static str {
    match provider.backend {
        Backend::Codex => CODEX,
        Backend::OpenAi => OPENAI,
    }
}

#[must_use]
pub fn label(provider: &Provider) -> &'static str {
    match provider.backend {
        Backend::Codex => "Codex",
        Backend::OpenAi => "OpenAI",
    }
}

pub fn preset(value: &str) -> Result<Provider, Error> {
    let (provider, rest) = value.split_once('/').ok_or(Error::Preset)?;
    let (model, effort) = rest.rsplit_once(':').ok_or(Error::Preset)?;
    if model.is_empty()
        || model
            .contains(|ch: char| ch.is_whitespace() || ch.is_control() || ch == '/' || ch == ':')
    {
        return Err(Error::Preset);
    }
    let model = model.to_owned();
    settings(provider, model, effort)
}

fn settings(provider: &str, model: String, effort: &str) -> Result<Provider, Error> {
    let backend = match provider {
        CODEX => Backend::Codex,
        OPENAI => Backend::OpenAi,
        _ => return Err(Error::Backend),
    };
    let effort = thinking(effort)?;
    Ok(Provider {
        backend,
        effort,
        model,
    })
}
