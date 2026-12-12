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

impl Default for Provider {
    fn default() -> Self {
        Self::parse(BUNDLED).expect("bundled provider.scm")
    }
}

impl Provider {
    #[must_use]
    pub fn label(&self) -> &'static str {
        match self.backend {
            Backend::Codex => "Codex",
            Backend::OpenAi => "OpenAI",
        }
    }

    pub fn parse(source: &str) -> Result<Self, &'static str> {
        let mut engine = Engine::new();
        let _values = engine
            .run(source.to_owned())
            .map_err(|_error| "cannot evaluate provider.scm")?;
        let field = |name: &str| match engine.extract_value(name) {
            Ok(SteelVal::StringV(value))
                if !value.trim().is_empty() && !value.contains(char::is_control) =>
            {
                Ok(value.to_string())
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
        Ok(Self {
            backend,
            effort,
            model: field("model")?,
        })
    }
}
