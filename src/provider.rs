#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid reasoning effort")]
    Effort,
    #[error("expected provider/model:level")]
    Preset,
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct Setting {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    pub source: String,
    pub value: String,
}

pub type Settings = std::collections::BTreeMap<String, Setting>;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Provider {
    pub effort: ThinkingLevel,
    pub effort_source: Option<String>,
    pub maximum: Option<String>,
    pub model: String,
    pub name: String,
    pub preset: String,
    pub revision: Option<std::sync::Arc<str>>,
    pub settings: Settings,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ThinkingLevel(String);

#[must_use]
pub fn thinking_text(level: &ThinkingLevel) -> &str {
    &level.0
}

#[must_use]
pub fn fast(active: &Provider) -> bool {
    active
        .settings
        .values()
        .any(|value| value.mode.as_deref() == Some("fast"))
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

pub fn preset(value: &str) -> Result<Provider, Error> {
    let (provider, rest) = value.split_once('/').ok_or(Error::Preset)?;
    let (model, level) = rest.rsplit_once(':').ok_or(Error::Preset)?;
    let invalid = |text: &str| {
        text.is_empty()
            || text.contains(|ch: char| {
                ch.is_whitespace() || ch.is_control() || ch == '/' || ch == ':'
            })
    };
    if invalid(provider) || invalid(model) {
        return Err(Error::Preset);
    }
    let effort = thinking(level)?;
    Ok(Provider {
        revision: None,
        effort,
        effort_source: None,
        maximum: None,
        model: model.to_owned(),
        name: provider.to_owned(),
        preset: value.to_owned(),
        settings: Settings::new(),
    })
}
