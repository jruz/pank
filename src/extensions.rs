use pank::provider::{self, Provider};
use std::{io, path, time::Duration};
use steel::{rvals::SteelVal, steel_vm::engine::Engine};
use tokio::time;

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
pub enum Extension {
    Activity,
    Adapter,
    Agent,
    Builtins,
    Commands,
    Config,
    Handoff,
    Instructions,
    Interface,
    Keybindings,
    Layout,
    Lifecycle,
    Preview,
    Prompt,
    Provider,
    Responses,
    Status,
    Stop,
    Theme,
    ToolView,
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

pub fn failed(renderer: &Renderer) -> bool {
    renderer.failed
}
pub fn active(settings: &Settings) -> &Provider {
    &settings.active
}
pub fn error(settings: &Settings) -> Option<&'static str> {
    settings.error
}

fn compile(source: &str) -> io::Result<Engine> {
    let mut engine = Engine::new();
    crate::capabilities::render::register(&mut engine);
    let api = include_str!("capabilities/ui.scm");
    let code = format!("{api}\n{source}");
    let Ok(_values) = engine.run(code) else {
        let failure = io::Error::other("Invalid Scheme renderer");
        return Err(failure);
    };
    Ok(engine)
}

pub fn file(extension: Extension) -> &'static str {
    match extension {
        Extension::Activity => "activity.scm",
        Extension::Keybindings => "keybindings.scm",
        Extension::Builtins => "builtins.scm",
        Extension::Adapter => "adapter.scm",
        Extension::Agent => "agent.scm",
        Extension::Commands => "commands.scm",
        Extension::Config => "config.scm",
        Extension::Handoff => "handoff.scm",
        Extension::Instructions => "instructions.scm",
        Extension::Interface => "interface.scm",
        Extension::Layout => "layout.scm",
        Extension::Lifecycle => "lifecycle.scm",
        Extension::Preview => "preview.scm",
        Extension::Prompt => "prompt.scm",
        Extension::Provider => "provider.scm",
        Extension::Responses => "responses.scm",
        Extension::Status => "status.scm",
        Extension::Stop => "stop.scm",
        Extension::Theme => "theme.scm",
        Extension::ToolView => "tool-view.scm",
        Extension::Tools => "tools.scm",
    }
}

fn render(extension: Extension, engine: &mut Engine, args: &[&str]) -> Option<String> {
    let (function, args) = match extension {
        Extension::Config => {
            if !matches!(engine.extract_value("round-limit"),Ok(SteelVal::IntV(value)) if value>0) {
                return None;
            }
            return match engine.extract_value("spinner") {
                Ok(SteelVal::BoolV(enabled)) => {
                    let state = enabled.to_string();
                    Some(state)
                }
                _ => None,
            };
        }
        Extension::Adapter
        | Extension::Agent
        | Extension::Commands
        | Extension::Handoff
        | Extension::Instructions
        | Extension::Lifecycle
        | Extension::Preview
        | Extension::Provider
        | Extension::Stop
        | Extension::Tools => {
            return None;
        }
        Extension::Activity => ("render-activity", args),
        Extension::Keybindings => ("on-input", args),
        Extension::Builtins => ("route-command", args),
        Extension::Interface => ("interface", args),
        Extension::Layout => ("layout", args),
        Extension::Prompt => ("render-prompt", args),
        Extension::Responses => ("render-response", args),
        Extension::ToolView => ("tool-view", args),
        Extension::Theme => ("theme", args),
        Extension::Status
            if matches!(
                engine.extract_value("render-dashboard"),
                Ok(SteelVal::Closure(_))
            ) =>
        {
            ("render-dashboard", args)
        }
        Extension::Status
            if matches!(
                engine.extract_value("render-footer"),
                Ok(SteelVal::Closure(_))
            ) =>
        {
            ("render-footer", args.get(..12)?)
        }
        Extension::Status => ("render-status", args.get(..2)?),
    };
    let values = args
        .iter()
        .map(|arg| {
            let text = (*arg).to_owned();
            let value = text.into();
            SteelVal::StringV(value)
        })
        .collect();
    let result = engine.call_function_by_name_with_args(function, values);
    let Ok(SteelVal::StringV(text)) = result else {
        return None;
    };
    let input = text.as_str();
    validate(extension, input)
}

fn validate(extension: Extension, input: &str) -> Option<String> {
    match extension {
        Extension::Layout => {
            let Ok(_spacing) = crate::theme::spacing(input) else {
                return None;
            };
        }
        Extension::Responses => {
            let Ok(_layout) = crate::theme::layout(input) else {
                return None;
            };
        }
        Extension::Theme => {
            let Ok(_palette) = crate::theme::parse(input) else {
                return None;
            };
        }
        Extension::Keybindings => {
            let Ok(_binding) = crate::editor::binding(input) else {
                return None;
            };
        }
        Extension::Activity => {}
        _ if input.is_empty() => return None,
        Extension::Adapter
        | Extension::Agent
        | Extension::Builtins
        | Extension::Commands
        | Extension::Config
        | Extension::Handoff
        | Extension::Instructions
        | Extension::Interface
        | Extension::Lifecycle
        | Extension::Preview
        | Extension::Prompt
        | Extension::Provider
        | Extension::Status
        | Extension::Stop
        | Extension::ToolView
        | Extension::Tools => {}
    }
    let output = input.to_owned();
    Some(output)
}

pub fn source(extension: Extension) -> &'static str {
    match extension {
        Extension::Activity => include_str!("../extensions/activity.scm"),
        Extension::Keybindings => include_str!("../extensions/keybindings.scm"),
        Extension::Builtins => include_str!("../extensions/builtins.scm"),
        Extension::Adapter => pank::runtime::ADAPTER,
        Extension::Agent => pank::runtime::AGENT,
        Extension::Commands => include_str!("../extensions/commands.scm"),
        Extension::Config => include_str!("../extensions/config.scm"),
        Extension::Handoff => include_str!("../extensions/handoff.scm"),
        Extension::Instructions => pank::instructions::BUNDLED,
        Extension::Interface => include_str!("../extensions/interface.scm"),
        Extension::Layout => include_str!("../extensions/layout.scm"),
        Extension::Lifecycle => include_str!("../extensions/lifecycle.scm"),
        Extension::Preview => pank::hooks::PREVIEW,
        Extension::Prompt => include_str!("../extensions/prompt.scm"),
        Extension::Provider => provider::BUNDLED,
        Extension::Responses => include_str!("../extensions/responses.scm"),
        Extension::Status => include_str!("../extensions/status.scm"),
        Extension::Stop => pank::hooks::STOP,
        Extension::Theme => include_str!("../extensions/theme.scm"),
        Extension::ToolView => include_str!("../extensions/tool-view.scm"),
        Extension::Tools => pank::hooks::TOOLS,
    }
}

pub async fn changed(renderer: &mut Renderer, args: &[&str]) {
    loop {
        renderer.poll.tick().await;
        let observed = match tokio::fs::read_to_string(&renderer.path).await {
            Ok(text) => Ok(text),
            Err(error) => {
                let kind = error.kind();
                if kind == io::ErrorKind::NotFound {
                    let embedded = source(renderer.extension).to_owned();
                    Ok(embedded)
                } else {
                    Err(kind)
                }
            }
        };
        if observed == renderer.observed {
            continue;
        }
        renderer.observed = observed;
        renderer.failed = true;
        if let Ok(code) = &renderer.observed
            && let Ok(mut candidate) = compile(code)
            && render(renderer.extension, &mut candidate, args).is_some()
        {
            let previous = std::mem::replace(&mut renderer.active, candidate);
            renderer.fallback = Some(previous);
            renderer.failed = false;
        }
        return;
    }
}

pub fn renderer(directory: &path::Path, extension: Extension) -> io::Result<Renderer> {
    let delay = Duration::from_millis(250);
    let mut poll = time::interval(delay);
    poll.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
    let code = source(extension);
    let active = compile(code)?;
    let text = code.to_owned();
    let name = file(extension);
    Ok(Renderer {
        active,
        extension,
        failed: false,
        fallback: None,
        observed: Ok(text),
        path: directory.join(name),
        poll,
    })
}

pub fn markdown(
    renderer: &mut Renderer,
    source: &str,
    colors: &crate::theme::Palette,
    width: usize,
) -> std::io::Result<Vec<ratatui::text::Line<'static>>> {
    let content = source.to_owned();
    let value = content.into();
    let args = vec![SteelVal::StringV(value)];
    let result = renderer
        .active
        .call_function_by_name_with_args("render-markdown", args)
        .map_err(|error| {
            let reason = error.to_string();
            io::Error::other(reason)
        })?;
    crate::capabilities::render::draw(&result, colors, width).map_err(io::Error::other)
}

pub fn tool_card(
    renderer: &mut Renderer,
    event: &serde_json::Value,
    colors: &crate::theme::Palette,
    width: usize,
) -> Result<Vec<ratatui::text::Line<'static>>, io::Error> {
    let value = crate::capabilities::render::data(event);
    let result = renderer
        .active
        .call_function_by_name_with_args("tool-card", vec![value])
        .map_err(|error| {
            let reason = error.to_string();
            io::Error::other(reason)
        })?;
    crate::capabilities::render::draw(&result, colors, width).map_err(io::Error::other)
}

pub fn text(renderer: &mut Renderer, args: &[&str]) -> String {
    if let Some(value) = render(renderer.extension, &mut renderer.active, args) {
        return value;
    }
    renderer.failed = true;
    if let Some(mut previous) = renderer.fallback.take()
        && let Some(value) = render(renderer.extension, &mut previous, args)
    {
        renderer.active = previous;
        return value;
    }
    let code = source(renderer.extension);
    let Ok(mut embedded) = compile(code) else {
        return "Invalid embedded renderer".to_owned();
    };
    let Some(value) = render(renderer.extension, &mut embedded, args) else {
        return "Embedded renderer failed".to_owned();
    };
    renderer.active = embedded;
    value
}

pub fn settings(directory: &path::Path) -> io::Result<Settings> {
    let active = provider::parse(provider::BUNDLED).map_err(io::Error::other)?;
    let name = file(Extension::Provider);
    Ok(Settings {
        active,
        error: None,
        observed: provider::BUNDLED.to_owned(),
        path: directory.join(name),
    })
}

pub async fn refresh(settings: &mut Settings) -> bool {
    let candidate = match tokio::fs::read_to_string(&settings.path).await {
        Ok(text) => text,
        Err(error) => {
            if error.kind() != io::ErrorKind::NotFound {
                settings.error = Some("cannot read provider.scm");
                settings.observed.clear();
                return false;
            }
            provider::BUNDLED.to_owned()
        }
    };
    if candidate == settings.observed {
        return false;
    }
    settings.observed = candidate;
    match provider::parse(&settings.observed) {
        Ok(active) => {
            settings.error = None;
            let different = settings.active != active;
            settings.active = active;
            different
        }
        Err(error) => {
            settings.error = Some(error);
            false
        }
    }
}

pub async fn configured_limit(directory: &path::Path) -> io::Result<std::num::NonZeroUsize> {
    let mut config = renderer(directory, Extension::Config)?;
    match tokio::fs::read_to_string(&config.path).await {
        Ok(code) => config.active = compile(&code)?,
        Err(error) => {
            if error.kind() != io::ErrorKind::NotFound {
                return Err(error);
            }
        }
    }
    request_limit(&config)
}

pub fn request_limit(renderer: &Renderer) -> Result<std::num::NonZeroUsize, io::Error> {
    let value = renderer
        .active
        .extract_value("round-limit")
        .map_err(|error| {
            let reason = error.to_string();
            io::Error::other(reason)
        })?;
    let SteelVal::IntV(limit) = value else {
        let error = io::Error::other("Expected integer round-limit");
        return Err(error);
    };
    let count = usize::try_from(limit).map_err(io::Error::other)?;
    std::num::NonZeroUsize::try_from(count).map_err(io::Error::other)
}
