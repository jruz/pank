use crate::{context, job_view, jobs, sessions};
use serde::Deserialize;
use tokio::sync::{mpsc, oneshot};

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Modal {
    Context,
    Help,
    Jobs,
    Palette,
    Sessions,
    Tools,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Input {
    Bottom,
    Close,
    Down,
    Focus,
    Fullscreen,
    Inspect,
    Main,
    Open,
    PageDown,
    PageUp,
    Snapshot,
    Subagents,
    Toggle,
    Top,
    Up,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Arguments {
    action: Input,
    colors: Option<bool>,
    modal: Option<Modal>,
    scope: Option<Scope>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    Modal,
    Screen,
}

pub struct Capture {
    pub colors: bool,
    pub reply: Reply,
    pub scope: Option<Scope>,
}

pub enum Action {
    Close,
    Context(context::Outline),
    Help,
    Inspect,
    Jobs(Box<job_view::Viewer>),
    Navigate(crate::editor::Binding),
    Palette,
    Sessions(Vec<sessions::Entry>),
    Tools,
}

pub type Reply = oneshot::Sender<Result<String, String>>;

pub enum Request {
    Control(Action, Reply),
    Snapshot(Capture),
}

tokio::task_local! {
    pub static TERMINAL: mpsc::Sender<Request>;
}

async fn prepare(
    input: Arguments,
    history: &context::Conversation,
    registry: &jobs::Registry,
    handlers: Option<&std::path::Path>,
    reply: Reply,
) -> Result<Request, String> {
    use crate::editor::Binding;
    if input.modal.is_some() && !matches!(input.action, Input::Open) {
        let reason = "modal requires open".to_owned();
        return Err(reason);
    }
    if (input.scope.is_some() || input.colors.is_some()) && !matches!(input.action, Input::Snapshot)
    {
        let reason = "scope and colors require snapshot".to_owned();
        return Err(reason);
    }
    let action = match input.action {
        Input::Snapshot => {
            let capture = Capture {
                scope: input.scope,
                colors: input.colors == Some(true),
                reply,
            };
            let request = Request::Snapshot(capture);
            return Ok(request);
        }
        Input::Inspect => Action::Inspect,
        Input::Open => match input.modal.ok_or("open requires modal")? {
            Modal::Tools => Action::Tools,
            Modal::Help => Action::Help,
            Modal::Palette => Action::Palette,
            Modal::Context => {
                let outline = context::outline(history);
                Action::Context(outline)
            }
            Modal::Sessions => {
                let target = history
                    .journal
                    .target
                    .as_ref()
                    .ok_or("Session storage is disabled")?;
                let entries = sessions::entries(&target.root, &target.project)
                    .await
                    .map_err(|error| error.to_string())?;
                Action::Sessions(entries)
            }
            Modal::Jobs => {
                let handlers = handlers.ok_or("Missing job handlers")?;
                let file = handlers.with_file_name("agent.gleam");
                let registry = jobs::Registry::clone(registry);
                let view = job_view::open(registry, file).await?;
                let boxed = Box::new(view);
                Action::Jobs(boxed)
            }
        },
        Input::Close => Action::Close,
        Input::Main => Action::Navigate(Binding::Compact),
        Input::Subagents => Action::Navigate(Binding::Full),
        Input::Toggle => Action::Navigate(Binding::ToggleOutput),
        Input::Up => Action::Navigate(Binding::Up),
        Input::Down => Action::Navigate(Binding::Down),
        Input::PageUp => Action::Navigate(Binding::PageUp),
        Input::PageDown => Action::Navigate(Binding::PageDown),
        Input::Top => Action::Navigate(Binding::Top),
        Input::Bottom => Action::Navigate(Binding::Bottom),
        Input::Focus => Action::Navigate(Binding::ToggleFocus),
        Input::Fullscreen => Action::Navigate(Binding::ToggleScreen),
    };
    let request = Request::Control(action, reply);
    Ok(request)
}

pub async fn request(
    raw: &str,
    history: &context::Conversation,
    registry: &jobs::Registry,
    handlers: Option<&std::path::Path>,
) -> Result<String, String> {
    let input = serde_json::from_str(raw).map_err(|error| error.to_string())?;
    let unavailable = "ui_control requires the current interactive terminal";
    let sender = TERMINAL
        .try_with(Clone::clone)
        .map_err(|error| format!("{unavailable}: {error}"))?;
    let (reply, result) = oneshot::channel();
    let request = prepare(input, history, registry, handlers, reply).await?;
    sender
        .send(request)
        .await
        .map_err(|error| format!("{unavailable}: {error}"))?;
    result
        .await
        .map_err(|error| format!("{unavailable}: {error}"))?
}
