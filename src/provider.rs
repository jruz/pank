use steel::{rvals::SteelVal, steel_vm::engine::Engine};

pub const BUNDLED: &str = include_str!("../extensions/provider.scm");

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Backend {
    Codex,
    OpenAi,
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

pub fn parse(source: &str) -> Result<Provider, &'static str> {
    let script = crate::config::embedded(source);
    parse_sources(&[script])
}

pub fn parse_sources(sources: &[crate::config::Script]) -> Result<Provider, &'static str> {
    let mut engine = Engine::new();
    for source in sources {
        let code = source.clone();
        let Ok(()) = crate::config::evaluate(&mut engine, code) else {
            return Err("cannot evaluate provider.scm");
        };
    }
    let field = |name: &str| match engine.extract_value(name) {
        Ok(SteelVal::StringV(value))
            if !value.trim().is_empty() && !value.contains(char::is_control) =>
        {
            let text = value.to_string();
            Ok(text)
        }
        _ => Err("expected nonempty provider, model and effort strings"),
    };
    let provider = field("provider")?;
    let model = field("model")?;
    let effort = field("effort")?;
    settings(&provider, model, effort)
}

pub fn preset(value: &str) -> Result<Provider, &'static str> {
    let error = "expected provider/model:level";
    let (provider, rest) = value.split_once('/').ok_or(error)?;
    let (model, effort) = rest.rsplit_once(':').ok_or(error)?;
    if model.trim().is_empty() || model.contains(char::is_control) {
        return Err(error);
    }
    let model = model.to_owned();
    let effort = effort.to_owned();
    settings(provider, model, effort)
}

fn settings(provider: &str, model: String, effort: String) -> Result<Provider, &'static str> {
    let backend = match provider {
        "codex" => Backend::Codex,
        "openai" => Backend::OpenAi,
        _ => return Err("provider must be codex or openai"),
    };
    if !matches!(
        effort.as_str(),
        "none" | "minimal" | "low" | "medium" | "high" | "xhigh"
    ) {
        return Err("invalid reasoning effort");
    }
    Ok(Provider {
        backend,
        effort,
        model,
    })
}
