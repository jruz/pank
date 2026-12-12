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
    let mut engine = Engine::new();
    let code = source.to_owned();
    let Ok(_values) = engine.run(code) else {
        return Err("cannot evaluate provider.scm");
    };
    let field = |name: &str| match engine.extract_value(name) {
        Ok(SteelVal::StringV(value))
            if !value.trim().is_empty() && !value.contains(char::is_control) =>
        {
            let text = value.to_string();
            Ok(text)
        }
        _ => Err("expected nonempty provider, model and effort strings"),
    };
    let backend = match field("provider")?.as_str() {
        "codex" => Backend::Codex,
        "openai" => Backend::OpenAi,
        _ => return Err("provider must be codex or openai"),
    };
    let effort = field("effort")?;
    if !matches!(
        effort.as_str(),
        "none" | "minimal" | "low" | "medium" | "high" | "xhigh"
    ) {
        return Err("invalid reasoning effort");
    }
    Ok(Provider {
        backend,
        effort,
        model: field("model")?,
    })
}
