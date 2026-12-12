use pank::provider::{self, Provider};
use std::{io, path, time::Duration};
use steel::{rvals::SteelVal, steel_vm::engine::Engine};
use tokio::time;

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
pub enum Extension {
    Commands,
    Handoff,
    Instructions,
    Preview,
    Prompt,
    Provider,
    Responses,
    Status,
    Stop,
    Theme,
    Tools,
}

pub struct Renderer {
    active: Engine,
    extension: Extension,
    failed: bool,
    fallback: Option<Engine>,
    observed: Result<String, io::ErrorKind>,
    path: path::PathBuf,
    poll: time::Interval,
}

pub struct Settings {
    active: Provider,
    error: Option<&'static str>,
    observed: String,
    path: path::PathBuf,
}

impl Extension {
    fn compile(source: &str) -> Option<Engine> {
        let mut engine = Engine::new();
        let _values = engine.run(source.to_owned()).ok()?;
        Some(engine)
    }

    pub fn file(self) -> &'static str {
        match self {
            Self::Commands => "commands.scm",
            Self::Handoff => "handoff.scm",
            Self::Instructions => "instructions.scm",
            Self::Preview => "preview.scm",
            Self::Prompt => "prompt.scm",
            Self::Provider => "provider.scm",
            Self::Responses => "responses.scm",
            Self::Status => "status.scm",
            Self::Stop => "stop.scm",
            Self::Theme => "theme.scm",
            Self::Tools => "tools.scm",
        }
    }

    fn render(self, engine: &mut Engine, args: &[&str]) -> Option<String> {
        let (function, args) = match self {
            Self::Commands
            | Self::Handoff
            | Self::Instructions
            | Self::Preview
            | Self::Provider
            | Self::Stop
            | Self::Tools => {
                return None;
            }
            Self::Prompt => ("render-prompt", args),
            Self::Responses => ("render-response", args),
            Self::Theme => ("theme", args),
            Self::Status if engine.extract_value("render-dashboard").is_ok() => {
                ("render-dashboard", args)
            }
            Self::Status if engine.extract_value("render-footer").is_ok() => {
                ("render-footer", args.get(..12)?)
            }
            Self::Status => ("render-status", args.get(..2)?),
        };
        let values = args
            .iter()
            .map(|arg| SteelVal::StringV((*arg).to_owned().into()))
            .collect();
        let result = engine.call_function_by_name_with_args(function, values);
        match result {
            Ok(SteelVal::StringV(text)) if matches!(self, Self::Responses) => {
                crate::theme::layout(text.as_str())
                    .is_ok()
                    .then(|| text.to_string())
            }
            Ok(SteelVal::StringV(text)) if matches!(self, Self::Theme) => {
                crate::theme::parse(text.as_str())
                    .is_ok()
                    .then(|| text.to_string())
            }
            Ok(SteelVal::StringV(text)) if !text.is_empty() => Some(text.to_string()),
            _ => None,
        }
    }

    pub fn source(self) -> &'static str {
        match self {
            Self::Commands => include_str!("../extensions/commands.scm"),
            Self::Handoff => include_str!("../extensions/handoff.scm"),
            Self::Instructions => pank::instructions::BUNDLED,
            Self::Preview => pank::hooks::PREVIEW,
            Self::Prompt => include_str!("../extensions/prompt.scm"),
            Self::Provider => provider::BUNDLED,
            Self::Responses => include_str!("../extensions/responses.scm"),
            Self::Status => include_str!("../extensions/status.scm"),
            Self::Stop => pank::hooks::STOP,
            Self::Theme => include_str!("../extensions/theme.scm"),
            Self::Tools => pank::hooks::TOOLS,
        }
    }
}

impl Renderer {
    pub async fn changed(&mut self, args: &[&str]) {
        loop {
            self.poll.tick().await;
            let source = match tokio::fs::read_to_string(&self.path).await {
                Ok(text) => Ok(text),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    Ok(self.extension.source().to_owned())
                }
                Err(error) => Err(error.kind()),
            };
            if self.observed == source {
                continue;
            }
            self.observed = source;
            // Never evaluate an untested replacement in the active interpreter.
            let candidate = self.observed.as_deref().ok().and_then(Extension::compile);
            self.failed = true;
            if let Some(mut engine) = candidate
                && self.extension.render(&mut engine, args).is_some()
            {
                self.fallback = Some(std::mem::replace(&mut self.active, engine));
                self.failed = false;
            }
            return;
        }
    }

    pub fn failed(&self) -> bool {
        self.failed
    }

    pub fn new(directory: &path::Path, extension: Extension) -> Self {
        let mut poll = time::interval(Duration::from_millis(250));
        poll.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
        let source = extension.source();
        Self {
            active: Extension::compile(source).expect("embedded renderer"),
            extension,
            failed: false,
            fallback: None,
            observed: Ok(source.to_owned()),
            path: directory.join(extension.file()),
            poll,
        }
    }

    pub fn text(&mut self, args: &[&str]) -> String {
        if let Some(text) = self.extension.render(&mut self.active, args) {
            return text;
        }
        // A renderer that passed validation can still fail on a later input.
        self.failed = true;
        if let Some(mut previous) = self.fallback.take()
            && let Some(text) = self.extension.render(&mut previous, args)
        {
            self.active = previous;
            return text;
        }
        self.active = Extension::compile(self.extension.source()).expect("embedded renderer");
        self.extension
            .render(&mut self.active, args)
            .unwrap_or_else(|| args.join(" "))
    }
}

impl Settings {
    pub fn active(&self) -> &Provider {
        &self.active
    }

    pub fn error(&self) -> Option<&'static str> {
        self.error
    }

    pub fn new(directory: &path::Path) -> io::Result<Self> {
        Ok(Self {
            active: provider::parse(provider::BUNDLED).map_err(io::Error::other)?,
            error: None,
            observed: provider::BUNDLED.to_owned(),
            path: directory.join(Extension::Provider.file()),
        })
    }

    pub async fn refresh(&mut self) -> bool {
        let source = match tokio::fs::read_to_string(&self.path).await {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => provider::BUNDLED.to_owned(),
            Err(_) => {
                self.error = Some("cannot read provider.scm");
                self.observed.clear();
                return false;
            }
        };
        if source == self.observed {
            return false;
        }
        self.observed = source;
        match provider::parse(&self.observed) {
            Ok(settings) => {
                self.error = None;
                let changed = self.active != settings;
                self.active = settings;
                changed
            }
            Err(error) => {
                self.error = Some(error);
                false
            }
        }
    }
}
