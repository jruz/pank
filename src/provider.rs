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
    pub effort: String,
    pub model: String,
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
    let effort = effort.to_owned();
    settings(provider, model, effort)
}

fn settings(provider: &str, model: String, effort: String) -> Result<Provider, Error> {
    let backend = match provider {
        "codex" => Backend::Codex,
        "openai" => Backend::OpenAi,
        _ => return Err(Error::Backend),
    };
    if !matches!(
        effort.as_str(),
        "none" | "minimal" | "low" | "medium" | "high" | "xhigh"
    ) {
        return Err(Error::Effort);
    }
    Ok(Provider {
        backend,
        effort,
        model,
    })
}
