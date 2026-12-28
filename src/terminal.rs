use crate::api_keys;
use crate::capabilities::{api, blocks, layout, render};
use crate::completion;
use crate::events::{Bus, Notice};
use crate::host::{self, Notices};
use crate::log_view;
use crate::modal;
use crate::modules::{self, Extension};
use crate::orchestration;
use crate::outcome;
use crate::session;
use crate::ui;
use crate::watch::{self, Changes};
use crate::{
    chat, config,
    context::{self, Conversation},
    hooks, instructions, reference, sessions, tool_log,
};
use crate::{
    editor::{self, Action, Binding},
    extensions::{self, Renderer, Settings},
    footer,
    herdr::{self, Reporter, State},
    theme,
};

use crossterm::event;
use futures_util::{FutureExt as _, StreamExt as _};
use ratatui::style::Stylize as _;
use std::{
    io::{self, Write as _},
    time::Duration,
};
use tracing::Instrument as _;

#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum Destination {
    Chat,
    Hidden,
    Tools,
}

#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum Command {
    ApiKeys,
    Cache,
    Context,
    Extension,
    Instructions,
    Job,
    Jobs,
    Log,
    New,
    Omit,
    Pick,
    Preview,
    Reference,
    Reload,
    Restore,
    Resume,
    Send,
    Sessions,
    StopJob,
    Usage,
    Workflow,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Config(#[from] std::env::VarError),
    #[error("Terminal disconnected")]
    Disconnected,
    #[error(transparent)]
    Http(#[from] reqwest::Error),
    #[error(transparent)]
    Instructions(#[from] instructions::Error),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("{0}; cleanup also failed: {1}")]
    Multiple(Box<Self>, Box<Self>),
    #[error(transparent)]
    Orchestration(#[from] orchestration::Error),
    #[error("handoff.scm: {0}")]
    Policy(&'static str),
    #[error(transparent)]
    Render(#[from] render::Error),
    #[error(transparent)]
    Selection(#[from] crate::selection::Error),
    #[error(transparent)]
    Session(#[from] session::Error),
    #[error(transparent)]
    Sessions(#[from] sessions::Error),
    #[error(transparent)]
    Size(#[from] std::num::TryFromIntError),
    #[error(transparent)]
    Theme(#[from] theme::Error),
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum SessionStep {
    Compact,
    Handoff,
    List,
    Pick,
    Reference,
    Reset,
    Resume,
}

#[derive(Debug)]
enum Request {
    Compact,
    Continue(String),
    Message(String),
    Summarize(String),
    WorkerNotice,
}

#[derive(Debug)]
enum Submission {
    Draft(String),
    Handoff,
    Prepared(Request),
}

enum Selection {
    Exit,
    Idle,
    Send(Request),
}

enum Alias {
    Draft(String),
    Notice(String),
}

enum Outcome {
    End(ui::TurnOutcome),
    Exit,
    Refresh,
    Submit(String),
}

pub type Render<'driver> = dyn FnMut(&mut Screen, bool) -> Result<(), Error> + Send + 'driver;
pub type Input<'driver> =
    dyn futures_util::Stream<Item = io::Result<event::Event>> + Unpin + Send + 'driver;

type AgentAction = futures_util::future::BoxFuture<'static, Result<Option<Submission>, Error>>;

type Notification = futures_util::future::BoxFuture<'static, Result<bool, crate::lifecycle::Error>>;

enum Flow {
    Continuation(String),
    Deciding(AgentAction),
    Exit,
    Idle,
    Steered,
}

pub struct Screen {
    api_keys: Option<api_keys::Dialog>,
    flow: Flow,
    log: Option<log_view::Viewer>,
    model: ui::Model,
    submissions: std::collections::VecDeque<String>,
    views: Views,
}

struct Overlays {
    context: Renderer,
    help: Renderer,
    sessions: Renderer,
    tools: Renderer,
}

struct Views {
    activity: Renderer,
    activity_until: Option<tokio::time::Instant>,
    bindings: Renderer,
    blocks: Vec<(String, extensions::BlockRenderer)>,
    builtins: Renderer,
    bus: Bus,
    changes: Changes,
    commands: std::path::PathBuf,
    completion: completion::Menu,
    config: Renderer,
    config_loading: bool,
    config_recovering: bool,
    conversation: layout::Cache,
    facts: tokio::sync::watch::Receiver<serde_json::Value>,
    handlers: std::path::PathBuf,
    handoff: std::path::PathBuf,
    initial_layout: Option<extensions::Layout>,
    input_hook: Option<Notification>,
    instructions: std::path::PathBuf,
    interface: Renderer,
    layout: Renderer,
    messages: Renderer,
    mouse: Renderer,
    notices: Notices,
    overlays: Box<Overlays>,
    prompt: Renderer,
    refresh: tokio::time::Interval,
    reporter: Reporter,
    responses: Renderer,
    settings: Settings,
    status: Renderer,
    status_context: Option<(reqwest::Client, Option<u16>)>,
    status_provider: Option<crate::provider::Provider>,
    status_request: Option<futures_util::future::BoxFuture<'static, Result<chat::Metrics, String>>>,
    stop_hook: Option<Notification>,
    theme: Renderer,
    visible: Vec<Extension>,
}

struct Draft {
    cursor: ratatui::layout::Position,
    geometry: editor::Geometry,
    height: u16,
    widget: ratatui::widgets::Paragraph<'static>,
    working: Option<ratatui::text::Line<'static>>,
}

enum Content {
    Conversation,
    Input,
    Messages(Box<ratatui::widgets::Paragraph<'static>>),
    Text {
        inset: u16,
        widget: Box<ratatui::widgets::Paragraph<'static>>,
    },
}

struct PreparedBlock {
    content: Content,
    height: u16,
    spec: blocks::Block,
}

struct PositionedBlock {
    content: Content,
    height: u16,
    region: ratatui::layout::Rect,
}

pub fn update(screen: &mut Screen, message: ui::Message<'_>) -> ui::Effect {
    ui::update(&mut screen.model, message)
}

fn show_text(screen: &mut Screen, text: &str) {
    let notice = ui::Message::Feedback(text);
    ui::update(&mut screen.model, notice);
}

fn enqueue(screen: &mut Screen, message: String) {
    let queued = ui::Message::Queue(&message);
    ui::update(&mut screen.model, queued);
    screen.submissions.push_back(message);
}

fn restore(screen: &mut Screen, draft: String) {
    let typed = editor::draft(&screen.model.editor);
    let text = if typed.is_empty() {
        draft
    } else {
        format!("{draft}\n{typed}")
    };
    let restore = ui::Message::Restore(text);
    ui::update(&mut screen.model, restore);
}

async fn load_renderer(
    directory: &std::path::Path,
    extension: Extension,
    changes: &Changes,
    replacement: bool,
) -> io::Result<Renderer> {
    if replacement && matches!(extension, Extension::Statusline | Extension::Layout) {
        let sources = modules::scripts(extension, directory).await;
        return extensions::replacement(directory, extension, changes, sources).await;
    }
    extensions::bundled(directory, extension, changes).await
}

fn block_extension(block: &blocks::Block) -> Extension {
    match block.body {
        blocks::Body::Conversation => Extension::Conversation,
        blocks::Body::Sized(component, _) => match component {
            blocks::Component::Activityline => Extension::Activityline,
            blocks::Component::Custom => Extension::Block,
            blocks::Component::Input => Extension::Input,
            blocks::Component::Messages => Extension::Messages,
            blocks::Component::Statusline => Extension::Statusline,
        },
    }
}

fn visible_blocks(specs: &[blocks::Block]) -> Vec<Extension> {
    specs
        .iter()
        .filter(|block| block.visible)
        .map(block_extension)
        .collect()
}

fn is_visible(views: &Views, extension: Extension) -> bool {
    views.visible.contains(&extension)
}

async fn initial_layout(
    directory: &std::path::Path,
    changes: &Changes,
) -> io::Result<(Renderer, extensions::Layout)> {
    let mut renderer = load_renderer(directory, Extension::Layout, changes, true).await?;
    tokio::task::spawn_blocking(move || {
        let prepared = extensions::layout(&mut renderer)?;
        Ok((renderer, prepared))
    })
    .await
    .map_err(io::Error::other)?
}

async fn load_overlays(
    directory: &std::path::Path,
    changes: &Changes,
) -> io::Result<Box<Overlays>> {
    let load = |extension| load_renderer(directory, extension, changes, true);
    let (context, help, sessions, tools) = tokio::try_join!(
        load(Extension::Context),
        load(Extension::Help),
        load(Extension::Sessions),
        load(Extension::ToolView),
    )?;
    let overlays = Overlays {
        context,
        help,
        sessions,
        tools,
    };
    let boxed = Box::new(overlays);
    Ok(boxed)
}

pub async fn new_screen(extensions: &std::path::Path, port: Option<u16>) -> io::Result<Screen> {
    let cwd = std::env::current_dir()?;
    let path = |extension| {
        let name = modules::file(extension);
        extensions.join(name)
    };
    let interval = Duration::from_secs(2);
    let settings = extensions::settings_in(extensions)?;
    let model = ui::init(&cwd);
    let provider = extensions::active(&settings);
    let initial_facts = crate::facts::snapshot(&model, &provider, &settings, None);
    api::publish(&initial_facts);
    let changes = watch::extensions(extensions).map_err(io::Error::other)?;
    let (bus, notices) = host::start(extensions, &changes, port);
    let layout_and_status = async {
        let (layout, initial) = initial_layout(extensions, &changes).await?;
        let visible = visible_blocks(&initial.blocks);
        let replace = visible.contains(&Extension::Statusline);
        let status = load_renderer(extensions, Extension::Statusline, &changes, replace).await?;
        Ok((layout, initial, visible, status))
    };
    let overlays = load_overlays(extensions, &changes);
    let load = |extension| load_renderer(extensions, extension, &changes, true);
    let (
        activity,
        messages,
        bindings,
        interface,
        builtins,
        config,
        mouse,
        prompt,
        overlays,
        responses,
        (layout, initial_layout, visible, status),
        theme,
    ) = tokio::try_join!(
        load(Extension::Activityline),
        load(Extension::Messages),
        load(Extension::Keybindings),
        load(Extension::Interface),
        load(Extension::Builtins),
        load(Extension::Config),
        load(Extension::Mouse),
        load(Extension::Input),
        Box::pin(overlays),
        load(Extension::Conversation),
        Box::pin(layout_and_status),
        load(Extension::Theme),
    )?;
    let directory = extensions.to_owned();
    let facts = crate::facts::subscribe(directory, &changes);
    let views = Views {
        facts,
        bus,
        changes,
        notices,
        refresh: tokio::time::interval(interval),
        activity,
        completion: completion::Menu::default(),
        activity_until: None,
        messages,
        blocks: Vec::new(),
        bindings,
        instructions: path(Extension::Instructions),
        interface,
        handlers: path(Extension::Tools),
        handoff: path(Extension::Handoff),
        initial_layout: Some(initial_layout),
        input_hook: None,
        stop_hook: None,
        builtins,
        commands: path(Extension::Commands),
        config,
        config_loading: false,
        config_recovering: false,
        conversation: layout::Cache::default(),
        layout,
        mouse,
        overlays,
        prompt,
        settings,
        reporter: Reporter::default(),
        responses,
        status,
        status_context: None,
        status_provider: None,
        status_request: None,
        theme,
        visible,
    };
    Ok(Screen {
        api_keys: None,
        log: None,
        submissions: std::collections::VecDeque::new(),
        model,
        flow: Flow::Idle,
        views,
    })
}

fn reload_provider(screen: &mut Screen) {
    extensions::start_refresh(&mut screen.views.settings);
}

fn selection_changed(screen: &mut Screen) {
    let next = extensions::active(&screen.views.settings);
    if screen
        .views
        .status_provider
        .as_ref()
        .is_some_and(|previous| previous.name == next.name && previous.model == next.model)
    {
        return;
    }
    ui::update(&mut screen.model, ui::Message::ProviderChanged);
    refresh_status(screen);
}

fn refresh_status(screen: &mut Screen) {
    let Some((client, port)) = &screen.views.status_context else {
        return;
    };
    let client = client.clone();
    let local_port = *port;
    let provider = extensions::active(&screen.views.settings);
    let owner = ui::Message::StatusPending(&provider);
    ui::update(&mut screen.model, owner);
    let status_provider = provider.clone();
    screen.views.status_provider = Some(status_provider);
    let directory = screen.views.handlers.with_file_name("");
    let request = Box::pin(async move {
        match crate::status::fetch(&client, local_port, &provider, &directory).await {
            Ok(metrics) => Ok(metrics),
            Err(error) => {
                let reason = error.to_string();
                Err(reason)
            }
        }
    });
    screen.views.status_request = Some(request);
}

fn replace_quotas(screen: &mut Screen, provider: &str) {
    let expired = ui::Message::QuotasExpired(provider);
    ui::update(&mut screen.model, expired);
    if extensions::active(&screen.views.settings).name == provider {
        refresh_status(screen);
    }
}

fn visible_call(views: &mut Views, model: &ui::Model) -> io::Result<Option<tool_log::Call>> {
    let calls = ui::newest_calls(model);
    let linger = extensions::linger(&mut views.activity)?;
    let now = std::time::Instant::now();
    let Some(shown) = tool_log::shown(calls, linger, now) else {
        return Ok(None);
    };
    views.activity_until = shown.until.map(tokio::time::Instant::from_std);
    let call = Some(shown.call);
    Ok(call)
}

fn activity(
    views: &mut Views,
    model: &ui::Model,
    colors: &theme::Palette,
    width: u16,
) -> Vec<ratatui::text::Line<'static>> {
    let columns = usize::from(width);
    let rows = visible_call(views, model).and_then(|visible| {
        let call = visible.as_ref();
        modal::last_call(call, &mut views.activity, colors, columns)
    });
    match rows {
        Ok(rows) => rows,
        Err(error) => {
            let message = error.to_string();
            vec![ratatui::text::Line::from(message)]
        }
    }
}

fn working(
    views: &mut Views,
    model: &ui::Model,
    colors: &theme::Palette,
    width: usize,
) -> io::Result<ratatui::text::Line<'static>> {
    let frame = if model.spinner_enabled {
        model.spinner.to_string()
    } else {
        String::new()
    };
    let status = [ui::phase(model), frame.as_str()];
    extensions::working(&mut views.prompt, status, colors, width)
}

fn colored_rows(rows: &str, colors: &theme::Palette) -> Vec<ratatui::text::Line<'static>> {
    rows.lines()
        .map(|row| {
            if let Some((name, text)) = row.split_once(' ') {
                if let Some(style) = theme::named(colors, name) {
                    let padded = format!(" {text}");
                    return ratatui::text::Line::styled(padded, style);
                }
                let Ok(color) = name.parse::<ratatui::style::Color>() else {
                    let value = row.to_owned();
                    return ratatui::text::Line::from(value);
                };
                let padded = format!(" {text}");
                return ratatui::text::Line::from(padded).fg(color);
            }
            let value = row.to_owned();
            ratatui::text::Line::from(value)
        })
        .collect()
}

fn load_instructions(
    views: &Views,
) -> impl std::future::Future<Output = Result<instructions::Snapshot, Error>> + use<> {
    let profile = extensions::launch_profile(&views.settings, &views.config);
    let named = extensions::role(&views.settings).is_some();
    let instructions_path = views.instructions.clone();
    let handoff = views.handoff.clone();
    async move {
        let profile = profile?;
        let mut snapshot = instructions::load(&profile, &instructions_path).await?;
        if named {
            return Ok(snapshot);
        }
        let file = handoff.as_path();
        let path = Some(file);
        let policy = hooks::policy(path, Extension::Handoff, "handoff", &["instructions"]).await;
        let prompt = match policy {
            Ok(value) => value,
            Err(reason) => {
                let error = Error::Policy(reason);
                return Err(error);
            }
        };
        if let Some(text) = prompt {
            snapshot.prompt = format!("{text}\n\n{}", snapshot.prompt);
        }
        Ok(snapshot)
    }
}

async fn feedback(
    handlers: &std::path::Path,
    event: &str,
    detail: &(impl std::fmt::Display + Sync),
) -> String {
    let file = handlers.with_file_name("interface.scm");
    let file = file.as_path();
    let path = Some(file);
    let detail = detail.to_string();
    let args = [event, &detail];
    match hooks::policy(path, Extension::Interface, "feedback", &args).await {
        Ok(Some(value)) => value,
        other => format!("interface.scm: {other:?}"),
    }
}

async fn report_feedback(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    execution: &mut session::Execution,
    event: &str,
    detail: &(impl std::fmt::Display + Sync),
) -> Result<(), Error> {
    let handlers = screen.views.handlers.clone();
    let task = feedback(&handlers, event, detail);
    let notice = responsive(terminal, events, screen, execution, task).await?;
    show_text(screen, &notice);
    Ok(())
}

async fn instruction_command(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    state: &mut session::Session,
    command: Command,
) -> Result<bool, Error> {
    let conversation = &mut state.conversation;
    match command {
        Command::Instructions => {
            let notice = instructions::report(&conversation.instructions);
            show_text(screen, &notice);
        }
        Command::Reload => {
            let load = load_instructions(&screen.views);
            let (event, detail) =
                match responsive(terminal, events, screen, &mut state.execution, load).await? {
                    Ok(snapshot) => {
                        conversation.instructions = snapshot;
                        let report = instructions::report(&conversation.instructions);
                        ("reloaded", report)
                    }
                    Err(error) => ("reload", error.to_string()),
                };
            report_feedback(
                terminal,
                events,
                screen,
                &mut state.execution,
                event,
                &detail,
            )
            .await?;
        }
        Command::ApiKeys
        | Command::Cache
        | Command::Workflow
        | Command::Context
        | Command::Extension
        | Command::Job
        | Command::Log
        | Command::Jobs
        | Command::New
        | Command::Omit
        | Command::Pick
        | Command::Preview
        | Command::Reference
        | Command::Restore
        | Command::Resume
        | Command::Send
        | Command::Sessions
        | Command::StopJob
        | Command::Usage => return Ok(false),
    }
    Ok(true)
}

async fn command_alias(commands: std::path::PathBuf, draft: String) -> Alias {
    let command = draft.trim();
    if !command.starts_with('/') || command.contains('\n') {
        return Alias::Draft(draft);
    }
    let args = [command];
    let file = commands.as_path();
    let source = Some(file);
    match hooks::policy(source, Extension::Commands, "handle-command", &args).await {
        Ok(None) => Alias::Draft(draft),
        Ok(Some(value)) if value.starts_with('/') => Alias::Draft(value),
        Ok(Some(value)) => Alias::Notice(value),
        Err(reason) => {
            let notice = format!("commands.scm: {reason}");
            Alias::Notice(notice)
        }
    }
}

async fn context_command(
    handlers: &std::path::Path,
    settings: &Settings,
    conversation: &mut Conversation,
    command: Command,
    arguments: &str,
    metrics: &chat::Metrics,
) -> Option<String> {
    let mut words = arguments.split_whitespace();
    let include = match command {
        Command::Usage => {
            let window = extensions::model_details(settings).context;
            let path = Some(handlers);
            let report = chat::usage_report(conversation, metrics, window, path).await;
            return Some(report);
        }
        Command::Cache => {
            let journal = &conversation.journal;
            let path = Some(handlers);
            let report = chat::cache_report(&journal.requests, journal.restored, path).await;
            return Some(report);
        }
        Command::Omit => false,
        Command::Restore => true,
        Command::ApiKeys
        | Command::Workflow
        | Command::Context
        | Command::Extension
        | Command::Instructions
        | Command::Job
        | Command::Log
        | Command::Jobs
        | Command::New
        | Command::Pick
        | Command::Preview
        | Command::Reference
        | Command::Reload
        | Command::Resume
        | Command::Send
        | Command::Sessions
        | Command::StopJob => return None,
    };
    let number = words.next().map(str::parse::<usize>);
    if let Some(Ok(turn)) = number
        && words.next().is_none()
    {
        let completed = context::turns(conversation);
        let notice = context::select(conversation, turn, include, completed);
        return Some(notice);
    }
    let hint = feedback(handlers, "turn", &"").await;
    Some(hint)
}

fn status_line(views: &mut Views) -> String {
    extensions::text(&mut views.status, &[])
}

fn renderer_errors(views: &Views) -> Vec<String> {
    let blocks = [
        (
            Extension::Activityline,
            &views.activity,
            "Activityline error",
        ),
        (
            Extension::Conversation,
            &views.responses,
            "Conversation error",
        ),
        (Extension::Input, &views.prompt, "Input error"),
        (Extension::Messages, &views.messages, "Messages error"),
        (Extension::Statusline, &views.status, "Statusline error"),
    ];
    let visible = blocks
        .into_iter()
        .filter(|(extension, _, _)| is_visible(views, *extension))
        .map(|(_, renderer, label)| (renderer, label));
    let handlers = [
        (&views.builtins, "Builtins error"),
        (&views.interface, "Interface error"),
        (&views.mouse, "Mouse error"),
        (&views.bindings, "Keybindings error"),
        (&views.layout, "Layout error"),
        (&views.config, "Config error"),
        (&views.overlays.context, "Context error"),
        (&views.theme, "Theme error"),
        (&views.overlays.help, "Help error"),
        (&views.overlays.sessions, "Sessions error"),
        (&views.overlays.tools, "Tool view error"),
    ];
    handlers
        .into_iter()
        .chain(visible)
        .filter_map(|(renderer, label)| {
            let reason = extensions::failure(renderer)?;
            let diagnostic = format!("{label}: {reason}");
            Some(diagnostic)
        })
        .collect()
}

fn system_line(
    views: &mut Views,
    model: &ui::Model,
    colors: &theme::Palette,
) -> Vec<ratatui::text::Line<'static>> {
    let mut hints = Vec::new();
    if model.exit_until.is_some() {
        let hint = extensions::text(&mut views.interface, &["exit"]);
        hints.push(hint);
    }
    let mut errors = Vec::new();
    if let ui::Status::Failed(reason) = &model.status {
        errors.push(format!("Status error: {reason}"));
    }
    if let Some(reason) = extensions::error(&views.settings) {
        let error = format!("Provider error: {reason}");
        errors.push(error);
    }
    let diagnostics = renderer_errors(views);
    errors.extend(diagnostics);
    if model.stop_until.is_some() && model.stop_workers {
        let active = model.agents;
        if active > 0 {
            let hint = extensions::text(&mut views.interface, &["interrupt-workers"]);
            let count = active.to_string();
            let label = hint.replace("%count%", &count);
            hints.push(label);
        }
    }
    if !model.stop_workers && model.stop_until.is_some() && model.processes > 0 {
        let hint = extensions::text(&mut views.interface, &["interrupt"]);
        hints.push(hint);
    }
    if model.native_mouse {
        let hint = extensions::text(&mut views.interface, &["selection"]);
        hints.push(hint);
    }
    if model.copied_until.is_some() {
        let hint = extensions::text(&mut views.interface, &["copied"]);
        hints.push(hint);
    }
    for (name, renderer) in &views.blocks {
        if let Some(reason) = extensions::block_error(renderer) {
            let error = format!("Block error: {name}: {reason}");
            errors.push(error);
        }
    }
    let hints = hints.join(" | ");
    let errors = errors.join(" | ");
    let rendered = extensions::text(
        &mut views.messages,
        &[&model.feedback.text, &hints, &errors],
    );
    colored_rows(&rendered, colors)
}

fn selection_style(views: &mut Views) -> Result<ratatui::style::Modifier, Error> {
    let name = extensions::text(&mut views.interface, &["selection-style"]);
    let modifier = crate::selection::style(&name)?;
    Ok(modifier)
}

fn delivery_labels(views: &mut Views) -> Result<layout::Labels, Error> {
    let name = extensions::text(&mut views.interface, &["error-color"]);
    let error = name.parse().map_err(io::Error::other)?;
    let pending = extensions::text(&mut views.interface, &["message-pending-style"]);
    let labels = layout::Labels {
        error,
        failed: extensions::text(&mut views.interface, &["message-failed"]),
        pending: render::roles(&pending)?,
    };
    Ok(labels)
}

fn draft(
    views: &mut Views,
    model: &ui::Model,
    area: ratatui::layout::Size,
    spacing: &theme::Spacing,
    colors: &theme::Palette,
) -> Result<Draft, Error> {
    let rendered = if is_visible(views, Extension::Input) {
        extensions::text(&mut views.prompt, &[editor::draft(&model.editor)])
    } else {
        editor::draft(&model.editor).to_owned()
    };
    let boxed = area.height >= 4 && area.width >= 4;
    let border = if boxed { 2 } else { 0 };
    let available = area.width.saturating_sub(border);
    let maximum = available.saturating_sub(1).midpoint(0);
    let padding = if boxed { spacing.input.min(maximum) } else { 0 };
    let width = usize::from(available - padding * 2);
    let (content, caret, column) = editor::layout(&model.editor, &rendered, width);
    let geometry = editor::geometry(&model.editor, &rendered, width);
    let rows = content.split('\n').count().max(caret + 1);
    let total = u16::try_from(rows)?;
    let cursor_x = u16::try_from(column)? + u16::from(boxed) + padding;
    let limit = area.height.midpoint(0).max(border + 1);
    let height = total.saturating_add(border).min(limit);
    let editor_offset = u16::try_from(caret + 1)?.saturating_sub(height - border);
    let cursor_y = u16::try_from(caret)? - editor_offset + u16::from(boxed);
    let frame_border = if boxed {
        let style = extensions::text(&mut views.interface, &["border"]);
        let kind = style.parse().map_err(io::Error::other)?;
        Some((padding, kind))
    } else {
        None
    };
    let working = if boxed && is_visible(views, Extension::Input) {
        let line = working(views, model, colors, width)?;
        Some(line)
    } else {
        None
    };
    let widget = layout::prompt(content, editor_offset, frame_border, colors);
    let cursor = ratatui::layout::Position::new(cursor_x, cursor_y);
    Ok(Draft {
        cursor,
        geometry,
        height,
        widget,
        working,
    })
}

fn text_content<Text>(text: Text, inset: u16) -> Content
where
    Text: Into<ratatui::text::Text<'static>>,
{
    let body = layout::wrapped(text);
    let widget = Box::new(body);
    Content::Text { inset, widget }
}

fn component_content(
    views: &mut Views,
    model: &ui::Model,
    component: blocks::Component,
    name: &str,
    (colors, width): (&theme::Palette, u16),
) -> Result<Content, Error> {
    let content = match component {
        blocks::Component::Input => Content::Input,
        blocks::Component::Statusline => {
            let source = status_line(views);
            let text = footer::styled(&source, colors);
            text_content(text, 1)
        }
        blocks::Component::Messages => {
            let rows = system_line(views, model, colors);
            let body = layout::wrapped(rows);
            let widget = Box::new(body);
            Content::Messages(widget)
        }
        blocks::Component::Activityline => {
            let inset = 1;
            let columns = width.saturating_sub(inset * 2);
            let rows = activity(views, model, colors, columns);
            let body = layout::clipped(rows);
            let widget = Box::new(body);
            Content::Text { inset, widget }
        }
        blocks::Component::Custom => {
            let (_, renderer) = views
                .blocks
                .iter_mut()
                .find(|(loaded, _)| loaded == name)
                .ok_or_else(|| io::Error::other("Missing custom block"))?;
            let source = extensions::block_text(renderer);
            let rows = colored_rows(&source, colors);
            text_content(rows, 0)
        }
    };
    Ok(content)
}

fn prepare_block(
    views: &mut Views,
    model: &ui::Model,
    area: ratatui::layout::Size,
    draft: &Draft,
    colors: &theme::Palette,
    spec: blocks::Block,
) -> Result<PreparedBlock, Error> {
    let content = match spec.body {
        blocks::Body::Conversation => Content::Conversation,
        blocks::Body::Sized(component, _) => {
            component_content(views, model, component, &spec.name, (colors, area.width))?
        }
    };
    let height = match &content {
        Content::Conversation => 0,
        Content::Input => draft.height,
        Content::Messages(widget) => {
            let rows = widget.line_count(area.width);
            u16::try_from(rows)?
        }
        Content::Text { inset, widget } => {
            let width = area.width.saturating_sub(*inset);
            let rows = widget.line_count(width);
            u16::try_from(rows)?
        }
    };
    Ok(PreparedBlock {
        content,
        height,
        spec,
    })
}

fn prepare_blocks(
    views: &mut Views,
    model: &ui::Model,
    area: ratatui::layout::Size,
    draft: &Draft,
    colors: &theme::Palette,
    specs: Vec<blocks::Block>,
) -> Result<Vec<PreparedBlock>, Error> {
    specs
        .into_iter()
        .filter(|block| block.visible)
        .map(|spec| prepare_block(views, model, area, draft, colors, spec))
        .collect()
}

fn position_blocks(
    area: ratatui::layout::Size,
    prepared: Vec<PreparedBlock>,
) -> Vec<PositionedBlock> {
    let rect = ratatui::layout::Rect::new(0, 0, area.width, area.height);
    let sizes = prepared
        .iter()
        .map(|block| (&block.spec, block.height))
        .collect::<Vec<_>>();
    let regions = layout::regions(rect, &sizes);
    prepared
        .into_iter()
        .zip(regions)
        .map(|(block, region)| PositionedBlock {
            content: block.content,
            height: block.height,
            region,
        })
        .collect()
}

fn selection_area(blocks: &[PositionedBlock]) -> ratatui::layout::Rect {
    let area = blocks
        .iter()
        .filter(|block| matches!(block.content, Content::Conversation | Content::Messages(_)))
        .map(|block| block.region)
        .filter(|area| !area.is_empty())
        .reduce(ratatui::layout::Rect::union);
    match area {
        Some(bounds) => bounds,
        None => ratatui::layout::Rect::ZERO,
    }
}

fn sync_blocks(views: &mut Views, specs: &[blocks::Block]) -> io::Result<()> {
    views.blocks.retain(|(name, _)| {
        specs
            .iter()
            .any(|block| block.visible && block.name == *name)
    });
    for spec in specs
        .iter()
        .filter(|block| block.visible && block_extension(block) == Extension::Block)
    {
        if views.blocks.iter().any(|(name, _)| *name == spec.name) {
            continue;
        }
        let renderer = extensions::custom(&views.layout, &spec.name)?;
        let name = spec.name.clone();
        views.blocks.push((name, renderer));
    }
    Ok(())
}

fn prepare_layout(views: &mut Views) -> io::Result<extensions::Layout> {
    views.activity_until = None;
    let prepared = match views.initial_layout.take() {
        Some(prepared) => prepared,
        None => extensions::layout(&mut views.layout)?,
    };
    views.visible = visible_blocks(&prepared.blocks);
    sync_blocks(views, &prepared.blocks)?;
    Ok(prepared)
}

fn paint_input(
    frame: &mut ratatui::Frame<'_>,
    region: ratatui::layout::Rect,
    draft: &Draft,
    focused: bool,
) {
    layout::paint(frame, region, &draft.widget);
    if focused && draft.cursor.x < region.width && draft.cursor.y < region.height {
        frame.set_cursor_position((region.x + draft.cursor.x, region.y + draft.cursor.y));
    }
}

fn paint_loading(
    frame: &mut ratatui::Frame<'_>,
    region: ratatui::layout::Rect,
    interface: &mut Renderer,
    colors: &theme::Palette,
) {
    let notice = extensions::text(interface, &["loading"]);
    let line = ratatui::text::Line::from(notice).fg(colors.accent);
    layout::paragraph(frame, region, line);
}

fn paint_captions(
    frame: &mut ratatui::Frame<'_>,
    region: ratatui::layout::Rect,
    working: ratatui::text::Line<'static>,
    (transcript, scroll): (&crate::transcript::Transcript, &crate::transcript::Scroll),
    (prompt, colors): (&mut Renderer, &theme::Palette),
) -> Result<Option<ratatui::layout::Rect>, Error> {
    let border = layout::border_row(region);
    let free = layout::left_caption(frame, border, working)?;
    let Some(messages) = crate::transcript::unseen(transcript, scroll) else {
        return Ok(None);
    };
    let room = layout::caption_room(free);
    let label = extensions::scroll_label(prompt, messages, colors, room)?;
    let painted = layout::right_caption(frame, free, label)?;
    Ok(painted)
}

fn paint_text(
    frame: &mut ratatui::Frame<'_>,
    region: ratatui::layout::Rect,
    inset: u16,
    widget: ratatui::widgets::Paragraph<'static>,
) {
    let width = region.width.saturating_sub(inset);
    let pane = ratatui::layout::Rect::new(region.x + inset, region.y, width, region.height);
    layout::paint(frame, pane, widget);
}

fn modal_renderers(views: &mut Views) -> modal::Renderers<'_> {
    modal::Renderers {
        context: &mut views.overlays.context,
        help: &mut views.overlays.help,
        interface: &mut views.interface,
        sessions: &mut views.overlays.sessions,
        tools: &mut views.overlays.tools,
    }
}

fn completion_menu(
    views: &mut Views,
    model: &ui::Model,
    loading: bool,
    colors: &theme::Palette,
    width: u16,
) -> io::Result<Vec<ratatui::text::Line<'static>>> {
    if loading || modal::open(&model.transcript.tools) || !is_visible(views, Extension::Input) {
        views.completion = completion::Menu::default();
        let lines = Vec::new();
        return Ok(lines);
    }
    let width = usize::from(width);
    if let Some(palette) = &model.palette {
        return extensions::palette_menu(&mut views.prompt, palette, colors, width);
    }
    completion::update(&mut views.completion, &mut views.prompt, &model.editor)?;
    completion::render(&views.completion, &mut views.prompt, colors, width)
}

fn view(
    terminal: &mut ratatui::Terminal<impl ratatui::backend::Backend<Error: Send + Sync + 'static>>,
    views: &mut Views,
    model: &ui::Model,
    loading: bool,
) -> Result<ui::Message<'static>, Error> {
    let area = terminal.size().map_err(io::Error::other)?;
    let provider = extensions::active(&views.settings);
    let dimensions = Some(area);
    let facts = crate::facts::snapshot(model, &provider, &views.settings, dimensions);
    api::publish(&facts);
    let prepared = prepare_layout(views)?;
    let spacing = prepared.spacing;
    let palette = extensions::text(&mut views.theme, &[]);
    let colors = theme::parse(&palette)?;
    let draft = draft(views, model, area, &spacing, &colors)?;
    let menu = completion_menu(views, model, loading, &colors, area.width)?;
    let blocks = prepare_blocks(views, model, area, &draft, &colors, prepared.blocks)?;
    let composition = position_blocks(area, blocks);
    let selectable = selection_area(&composition);
    let modifier = selection_style(views)?;
    let labels = delivery_labels(views)?;
    let mut scroll = model.transcript.scroll;
    let mut tools = modal::placement(&model.transcript.tools);
    let mut surface = Ok(None);
    let mut scroll_label = Ok(None);
    let mut border = None;
    let mut messages = crate::feedback::Viewport {
        offset: model.feedback.viewport.offset,
        ..crate::feedback::Viewport::default()
    };
    terminal
        .draw(|frame| {
            for block in composition {
                let region = block.region;
                if region.height == 0 {
                    continue;
                }
                match block.content {
                    Content::Conversation => {
                        if loading {
                            paint_loading(frame, region, &mut views.interface, &colors);
                        } else {
                            layout::render(
                                frame,
                                region,
                                &model.transcript,
                                &mut scroll,
                                &colors,
                                (&mut views.responses, &mut views.conversation, &labels),
                                &spacing,
                            );
                        }
                    }
                    Content::Input => {
                        let focused = !modal::open(&model.transcript.tools);
                        paint_input(frame, region, &draft, focused);
                        border = Some(region);
                    }
                    Content::Messages(widget) => {
                        let overflow =
                            extensions::text(&mut views.interface, &["messages-overflow"]);
                        messages = layout::messages(
                            frame,
                            region,
                            (*widget, block.height),
                            messages.offset,
                            &overflow,
                            &colors,
                        );
                    }
                    Content::Text { inset, widget } => {
                        paint_text(frame, region, inset, *widget);
                    }
                }
            }
            surface =
                crate::selection::capture(frame, selectable, &model.selection, modifier, loading);
            if let (Some(region), Some(line)) = (border, draft.working.clone()) {
                let drawing = (&mut views.prompt, &colors);
                let reading = (&model.transcript, &scroll);
                scroll_label = paint_captions(frame, region, line, reading, drawing);
            }
            layout::completion(frame, border, menu);
            layout::hyperlinks(frame, &mut views.conversation);
            if !loading {
                let renderers = modal_renderers(views);
                tools = modal::render(frame, &model.transcript.tools, &colors, renderers);
            }
        })
        .map_err(io::Error::other)?;
    let arrangement = ui::Arrangement {
        editor: draft.geometry,
        messages,
        scroll,
        scroll_label: scroll_label?,
        surface: surface?,
        tools,
    };
    let layout = ui::Message::Layout(arrangement);
    Ok(layout)
}

pub async fn input(
    events: &mut Input<'_>,
    screen: &mut Screen,
    execution: &mut session::Execution,
    turn: Option<&mut session::Turn<'_>>,
) -> Result<ui::Message<'static>, Error> {
    let watching = screen.log.is_some();
    let next = tokio::select! {
        biased;
        event = events.next() => event,
        ()=tokio::time::sleep(Duration::from_millis(200)),if watching=>{
            if let Some(view)=&mut screen.log {log_view::refresh(view).await;}
            return Ok(ui::Message::Refresh);
        }
        message = background(screen, execution, turn) => return message,
    };
    let event = next.ok_or(Error::Disconnected)??;
    if let Some(dialog) = &mut screen.api_keys {
        if api_keys::handle(dialog, &mut screen.views.bindings, event) {
            screen.api_keys = None;
        }
        return Ok(ui::Message::Refresh);
    }
    if let Some(view) = &mut screen.log {
        if log_view::handle(view, event).await {
            screen.log = None;
        }
        return Ok(ui::Message::Refresh);
    }
    translate(screen, event)
}

async fn after(deadline: Option<tokio::time::Instant>) {
    match deadline {
        Some(time) => tokio::time::sleep_until(time).await,
        None => std::future::pending().await,
    }
}

fn expiry(screen: &Screen) -> impl Future<Output = ui::Message<'static>> + use<> {
    let model = &screen.model;
    let activity = after(screen.views.activity_until);
    let exit = after(model.exit_until);
    let copied = after(model.copied_until);
    let stop = after(model.stop_until);
    let next = ui::next_countdown(model);
    let countdown = after(next);
    async move {
        tokio::select! {
            () = activity => ui::Message::Refresh,
            () = exit => ui::Message::ExitExpired,
            () = copied => ui::Message::CopyExpired,
            () = stop => ui::Message::StopExpired,
            () = countdown => ui::Message::Refresh,
        }
    }
}

fn settings_refreshed(screen: &mut Screen, changed: bool, named: bool) {
    if changed && (named || extensions::role(&screen.views.settings).is_some()) {
        screen.views.config_recovering = true;
    }
    if extensions::error(&screen.views.settings).is_some()
        || extensions::role(&screen.views.settings).is_some()
    {
        return;
    }
    if changed {
        selection_changed(screen);
    }
    if screen.views.status_provider.is_none() {
        refresh_status(screen);
    }
}

async fn requested<T>(request: Option<&mut futures_util::future::BoxFuture<'static, T>>) -> T {
    match request {
        Some(task) => task.await,
        None => std::future::pending().await,
    }
}

async fn appearance_changed(layout: &mut Renderer, theme: &mut Renderer) {
    tokio::select! {
        () = extensions::changed(layout, &[]) => {},
        () = extensions::changed(theme, &[]) => {},
    }
}

async fn overlays_changed(overlays: &mut Overlays, keys: &mut Option<api_keys::Dialog>) {
    tokio::select! {
        () = api_keys::settle(keys) => {},
        () = extensions::changed(&mut overlays.context, &["0", "0", ""]) => {},
        () = extensions::changed(&mut overlays.help, &[]) => {},
        () = extensions::changed(&mut overlays.sessions, &["", "ready", "", "0", "0", ""]) => {},
        () = extensions::changed(&mut overlays.tools, &["compact"]) => {},
    }
}

async fn prompt_changed(menu: &mut completion::Menu, prompt: &mut Renderer, args: &[&str]) {
    tokio::select! {
        () = completion::changed(menu) => {},
        () = extensions::changed(prompt, args) => *menu = completion::Menu::default(),
    }
}

async fn background(
    screen: &mut Screen,
    execution: &mut session::Execution,
    turn: Option<&mut session::Turn<'_>>,
) -> Result<ui::Message<'static>, Error> {
    let prompt_args = [editor::draft(&screen.model.editor)];
    let expiration = expiry(screen);
    let expired = Box::pin(expiration);
    let refresh = ui::Message::Refresh;
    let named = extensions::role(&screen.views.settings).is_some();
    let registry = session::registry(execution);
    let reserve = crate::jobs::reserve(&registry);
    let activity = hooks::activity(reserve);
    tokio::select! {
        notice = hook_update(activity, screen.model.hook, &mut screen.views.input_hook, &mut screen.views.stop_hook) => {
            hook_feedback(screen, notice);
            Ok(refresh)
        },
        message = expired => Ok(message),
        result = session::poll(turn, execution) => {
            let event = ui::Message::Agent(result?);
            Ok(event)
        },
        result = screen.views.facts.changed() => {
            result.map_err(io::Error::other)?;
            let facts = screen.views.facts.borrow_and_update().clone();
            let update = ui::Message::Facts(facts);
            Ok(update)
        },
        changed = extensions::refresh(&mut screen.views.settings), if extensions::loading(&screen.views.settings) => {
            settings_refreshed(screen, changed, named);
            Ok(refresh)
        },
        result = requested(screen.views.status_request.as_mut()) => {
            screen.views.status_request = None;
            Ok(ui::Message::Status(result))
        },
        _tick = screen.views.refresh.tick() => {
            Ok(refresh)
        },
        () = watch::changed(&mut screen.views.changes), if screen.model.state != State::Working && !extensions::loading(&screen.views.settings) => {
            reload_provider(screen);
            Ok(refresh)
        },
        Some(notice) = screen.views.notices.recv() => {
            report_notice(screen, notice);
            Ok(refresh)
        },
        () = extensions::changed(&mut screen.views.config,&[]), if !screen.views.config_loading => {
            let enabled = extensions::text(&mut screen.views.config, &[]) == "true";
            let spinner = ui::Message::Spinner(enabled);
            Ok(spinner)
        },
        () = extensions::changed(&mut screen.views.messages,&["", "", ""]), if is_visible(&screen.views, Extension::Messages) => Ok(refresh),
        result = extensions::changed_blocks(&mut screen.views.blocks) => {
            result?;
            Ok(refresh)
        },
        () = extensions::changed(&mut screen.views.activity,&[]), if is_visible(&screen.views, Extension::Activityline) => Ok(refresh),
        () = extensions::changed(&mut screen.views.builtins,&["probe", ""]) => Ok(refresh),
        () = extensions::changed(&mut screen.views.bindings,&["Enter","false","false","false","chat","idle","sample","false","false"]) => Ok(refresh),
        () = extensions::changed(&mut screen.views.mouse,&["press","left","false","false","false","chat","0","0","none"]) => Ok(refresh),
        () = extensions::changed(&mut screen.views.interface,&["loading"]) => Ok(refresh),
        () = appearance_changed(&mut screen.views.layout, &mut screen.views.theme) => Ok(refresh),
        () = extensions::changed(&mut screen.views.responses,&["sample", "80"]), if is_visible(&screen.views, Extension::Conversation) => Ok(refresh),
        () = overlays_changed(&mut screen.views.overlays, &mut screen.api_keys) => Ok(refresh),
        () = extensions::changed(&mut screen.views.status,&[]), if is_visible(&screen.views, Extension::Statusline) => Ok(refresh),
        () = prompt_changed(&mut screen.views.completion, &mut screen.views.prompt, &prompt_args), if is_visible(&screen.views, Extension::Input) => Ok(refresh),
    }
}

fn choose_palette(
    prompt: &mut Renderer,
    palette: &editor::Palette,
    mut pressed: ui::Key,
) -> io::Result<ui::Message<'static>> {
    pressed.shortcut = extensions::palette_action(prompt, palette)?;
    if matches!(
        pressed.shortcut,
        editor::Shortcut::Key {
            binding: Binding::Ignore,
            ..
        }
    ) {
        return Ok(ui::Message::Refresh);
    }
    let message = ui::Message::PaletteChosen(pressed);
    Ok(message)
}

fn input_mode(model: &ui::Model) -> &'static str {
    if model.palette.is_some() {
        return "palette";
    }
    modal::mode(&model.transcript.tools)
}

fn armed_action(model: &ui::Model, now: tokio::time::Instant) -> &'static str {
    if model.stop_until.is_some_and(|time| now < time) {
        if model.stop_workers && model.agents > 0 {
            return "workers";
        }
        if !model.stop_workers && model.processes > 0 {
            return "jobs";
        }
    }
    if model.exit_until.is_some_and(|time| now < time) {
        return "true";
    }
    "false"
}

fn key_message(screen: &mut Screen, key: event::KeyEvent) -> Result<ui::Message<'static>, Error> {
    let name = if let event::KeyCode::Char(ch) = key.code {
        ch.to_string()
    } else {
        format!("{:?}", key.code)
    };
    let flag = |modifier| {
        if key.modifiers.contains(modifier) {
            "true"
        } else {
            "false"
        }
    };
    let mode = input_mode(&screen.model);
    let character = matches!(key.code, event::KeyCode::Char(_)).to_string();
    let now = tokio::time::Instant::now();
    let armed = armed_action(&screen.model, now);
    let modifiers = [
        name.as_str(),
        flag(event::KeyModifiers::CONTROL),
        flag(event::KeyModifiers::ALT),
        flag(event::KeyModifiers::SHIFT),
    ];
    if screen.model.palette.is_none()
        && !modal::open(&screen.model.transcript.tools)
        && completion::key(
            &mut screen.views.completion,
            &mut screen.views.bindings,
            &modifiers,
            &mut screen.model.editor,
        )?
    {
        return Ok(ui::Message::Refresh);
    }
    let draft = editor::draft(&screen.model.editor);
    let [key_name, control, alt, shift] = modifiers;
    let args = [
        key_name,
        control,
        alt,
        shift,
        mode,
        ui::phase(&screen.model),
        draft,
        &character,
        armed,
    ];
    let request = extensions::text(&mut screen.views.bindings, &args);
    let shortcut = editor::binding(&request).map_err(io::Error::other)?;
    if matches!(
        shortcut,
        editor::Shortcut::Key {
            binding: Binding::Cancel
                | Binding::Interrupt
                | Binding::StopJobs
                | Binding::StopWorkers
                | Binding::ConfirmExit
                | Binding::Exit,
            ..
        }
    ) && key.kind != event::KeyEventKind::Press
    {
        return Ok(ui::Message::Refresh);
    }
    let pressed = ui::Key {
        name,
        now,
        shortcut,
    };
    if let Some(palette) = &screen.model.palette
        && request == "submit"
    {
        let chosen = choose_palette(&mut screen.views.prompt, palette, pressed)?;
        return Ok(chosen);
    }
    let message = ui::Message::Key(pressed);
    Ok(message)
}
fn invalid_action(screen: &mut Screen, file: &str, action: &str) {
    let notice = format!("{file}: invalid action {action}\n");
    show_text(screen, &notice);
}

async fn local_action(
    request: (Command, &str, &str, &str),
    state: &session::Session,
    screen: &mut Screen,
) -> Result<bool, Error> {
    let (command, route, name, arguments) = request;
    match command {
        Command::ApiKeys => match api_keys::open(&mut screen.views.prompt) {
            Ok(dialog) => screen.api_keys = Some(dialog),
            Err(error) => {
                let message = error.to_string();
                show_text(screen, &message);
            }
        },
        Command::Context => {
            let turns = context::outline(&state.conversation);
            let opened = ui::Message::ContextOpened(turns);
            ui::update(&mut screen.model, opened);
        }
        Command::Extension => session::command(&state.execution, name, arguments),
        Command::Preview => {
            let directory = screen.views.handlers.parent();
            let card = chat::preview(directory, arguments).await;
            show_text(screen, &card);
        }
        Command::Log => {
            let registry = session::registry(&state.execution);
            let file = screen.views.handlers.with_file_name("agent.scm");
            match log_view::open(registry, file, arguments).await {
                Ok(view) => screen.log = Some(view),
                Err(error) => show_text(screen, &error),
            }
        }
        Command::Jobs | Command::Job | Command::StopJob => {
            let path = screen.views.handlers.with_file_name("agent.scm");
            let message = session::job_command(&state.execution, &path, route, arguments).await;
            show_text(screen, &message);
        }
        Command::Cache
        | Command::Workflow
        | Command::Instructions
        | Command::New
        | Command::Omit
        | Command::Pick
        | Command::Reference
        | Command::Reload
        | Command::Restore
        | Command::Resume
        | Command::Send
        | Command::Sessions
        | Command::Usage => return Ok(false),
    }
    Ok(true)
}

fn begin_exit(terminal: &mut Render<'_>, screen: &mut Screen) -> Result<(), Error> {
    screen.flow = Flow::Exit;
    let notice = extensions::text(&mut screen.views.interface, &["closing"]);
    show_text(screen, &notice);
    terminal(screen, false)
}

fn provider_ready(screen: &Screen) -> bool {
    !extensions::loading(&screen.views.settings)
        && extensions::error(&screen.views.settings).is_none()
        && !(screen.views.config_recovering && extensions::failure(&screen.views.config).is_some())
}

async fn provider_settled(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    execution: &mut session::Execution,
) -> Result<bool, Error> {
    while extensions::loading(&screen.views.settings)
        || extensions::evaluating(&screen.views.config)
    {
        paint(terminal, screen, execution)?;
        let message = input(events, screen, execution, None).await?;
        match effect(screen, execution, None, message).await? {
            Outcome::Refresh | Outcome::End(_) => {}
            Outcome::Exit => {
                begin_exit(terminal, screen)?;
                return Ok(false);
            }
            Outcome::Submit(submission) => enqueue(screen, submission),
        }
    }
    let ready = provider_ready(screen);
    Ok(ready)
}

fn report_notice(screen: &mut Screen, notice: Notice) {
    match notice {
        Notice::Fact(name, fact) => {
            let published = ui::Message::Published(name, fact);
            ui::update(&mut screen.model, published);
        }
        Notice::Quotas(provider) => replace_quotas(screen, &provider),
        Notice::Submit(text) => enqueue(screen, text),
        Notice::Feedback(text) => {
            let line = format!("\n{text}\n");
            show_text(screen, &line);
        }
        Notice::Tool(text) => {
            let tool = ui::Message::ToolNotice(text);
            ui::update(&mut screen.model, tool);
        }
    }
}

fn report_job(screen: &mut Screen, shown: bool, text: String) {
    let event = if shown { "job_settled" } else { "job_complete" };
    let destination = extensions::text(&mut screen.views.interface, &[event]);
    let notice = match clap::ValueEnum::from_str(&destination, false) {
        Ok(Destination::Hidden) => return,
        Ok(Destination::Tools) => Notice::Tool(text),
        Ok(Destination::Chat) => Notice::Feedback(text),
        Err(reason) => Notice::Feedback(reason),
    };
    report_notice(screen, notice);
}

fn setup_workers(
    screen: &mut Screen,
    client: &reqwest::Client,
    port: Option<u16>,
) -> Result<Option<orchestration::Parent>, Error> {
    let views = &mut screen.views;
    match orchestration::configured(
        &views.settings,
        &mut views.config,
        client,
        port,
        &views.handlers,
        &views.instructions,
    ) {
        Ok(parent) => {
            let ready = Some(parent);
            Ok(ready)
        }
        Err(error) => {
            if !matches!(error, orchestration::Error::Roles(_)) {
                let failure = Error::Orchestration(error);
                return Err(failure);
            }
            let message = error.to_string();
            let failure = ui::Message::SendFailed(message);
            ui::update(&mut screen.model, failure);
            Ok(None)
        }
    }
}
async fn run_turn(
    terminal: &mut Render<'_>,
    screen: &mut Screen,
    events: &mut Input<'_>,
    work: (&mut Conversation, &mut session::Execution),
    client: &reqwest::Client,
    port: Option<u16>,
) -> Result<ui::TurnOutcome, Error> {
    let (request, execution) = work;
    let provider = extensions::active(&screen.views.settings).clone();
    let Some(parent) = setup_workers(screen, client, port)? else {
        return Ok(ui::TurnOutcome::Failed);
    };
    let mut turn = session::start(&parent, &provider, request, execution);
    screen.flow = Flow::Idle;
    let begin = ui::Message::Begin(&provider);
    ui::update(&mut screen.model, begin);
    let result = present(terminal, screen, events, &mut turn, execution).await;
    session::close(turn, |delta| {
        let event = if let chat::Update::Steered(message) = delta {
            ui::Message::Retain(message)
        } else {
            let update = session::Event::Update(delta);
            ui::Message::Agent(update)
        };
        ui::update(&mut screen.model, event);
    })
    .await;
    result
}

async fn workflow(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    state: &mut session::Session,
    action_name: &str,
) -> Result<Option<SessionStep>, Error> {
    let pending = (!editor::draft(&screen.model.editor).is_empty()).to_string();
    let facts = screen.model.facts.to_string();
    let empty = state.conversation.history.is_empty().to_string();
    let args = [action_name, &pending, &facts, &empty];
    let file = screen.views.handoff.clone();
    let file = file.as_path();
    let path = Some(file);
    let policy = hooks::policy(path, Extension::Handoff, "session-workflow", &args);
    let result = responsive(terminal, events, screen, &mut state.execution, policy).await?;
    if matches!(screen.flow, Flow::Exit) {
        return Ok(None);
    }
    let action = match result {
        Ok(Some(value)) => value,
        other => {
            let error = match other {
                Err(reason) => Error::Policy(reason),
                Ok(_) => Error::Policy("missing workflow"),
            };
            report_feedback(
                terminal,
                events,
                screen,
                &mut state.execution,
                "handoff",
                &error,
            )
            .await?;
            return Ok(None);
        }
    };
    if let Some(notice) = action.strip_prefix("notice ") {
        show_text(screen, notice);
        return Ok(None);
    }
    let Ok(step) = <SessionStep as clap::ValueEnum>::from_str(&action, false) else {
        invalid_action(screen, "handoff.scm", &action);
        return Ok(None);
    };
    let selected = Some(step);
    Ok(selected)
}

async fn session_action(
    events: &mut Input<'_>,
    terminal: &mut Render<'_>,
    message: (String, Command, String, String),
    screen: &mut Screen,
    state: &mut session::Session,
) -> Result<Option<Request>, Error> {
    let (draft, command, arguments, route) = message;
    if !matches!(
        command,
        Command::New
            | Command::Pick
            | Command::Reference
            | Command::Sessions
            | Command::Resume
            | Command::Workflow
    ) {
        let request = Request::Message(draft);
        let sent = Some(request);
        return Ok(sent);
    }
    let action_name = if command == Command::Workflow {
        draft.trim()
    } else {
        route.as_str()
    };
    let Some(step) = workflow(terminal, events, screen, state, action_name).await? else {
        return Ok(None);
    };
    match step {
        SessionStep::Reset => {
            let fresh = Conversation::default();
            reset(
                terminal,
                events,
                screen,
                state,
                fresh,
                session::Transition::Switch,
            )
            .await?;
        }
        SessionStep::List => {
            let listing = sessions::list(&state.root, &state.project);
            let result =
                responsive(terminal, events, screen, &mut state.execution, listing).await?;
            if matches!(screen.flow, Flow::Exit) {
                return Ok(None);
            }
            let notice = match result {
                Ok(list) => list,
                Err(error) => feedback(&screen.views.handlers, "sessions", &error).await,
            };
            show_text(screen, &notice);
        }
        SessionStep::Pick => pick_session(terminal, events, screen, state, draft).await?,
        SessionStep::Reference => {
            let request = reference_request(terminal, events, screen, state, draft, &arguments);
            return Box::pin(request).await;
        }
        SessionStep::Resume => {
            terminal(screen, true)?;
            let loading = sessions::load(&state.root, &state.project, &arguments);
            let result =
                responsive(terminal, events, screen, &mut state.execution, loading).await?;
            if matches!(screen.flow, Flow::Exit) {
                return Ok(None);
            }
            match result {
                Ok(saved) => {
                    if !reset(
                        terminal,
                        events,
                        screen,
                        state,
                        saved,
                        session::Transition::Switch,
                    )
                    .await?
                    {
                        return Ok(None);
                    }
                    replay_session(terminal, screen, &state.conversation)?;
                }
                Err(error) => {
                    let notice = feedback(&screen.views.handlers, "resume", &error).await;
                    show_text(screen, &notice);
                }
            }
        }
        SessionStep::Compact => {
            if sendable(terminal, events, screen, state).await? {
                let request = Some(Request::Compact);
                return Ok(request);
            }
        }
        SessionStep::Handoff => {
            return summary_request(terminal, events, screen, state).await;
        }
    }
    Ok(None)
}

async fn pick_session(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    state: &mut session::Session,
    draft: String,
) -> Result<(), Error> {
    let command = draft.trim().to_owned();
    let opened = ui::Message::SessionsOpened(command);
    ui::update(&mut screen.model, opened);
    let loading = sessions::entries(&state.root, &state.project);
    let listing = match responsive(terminal, events, screen, &mut state.execution, loading).await? {
        Ok(entries) => Ok(entries),
        Err(error) => {
            let reason = feedback(&screen.views.handlers, "sessions", &error).await;
            Err(reason)
        }
    };
    let listed = ui::Message::SessionsListed(listing);
    ui::update(&mut screen.model, listed);
    Ok(())
}

async fn save_current(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    state: &mut session::Session,
) -> Result<bool, Error> {
    if state.conversation.history.is_empty() {
        return Ok(true);
    }
    let saving = session::checkpoint(
        &state.root,
        &state.project,
        &state.id,
        &mut state.conversation,
    );
    let saved = responsive(terminal, events, screen, &mut state.execution, saving).await?;
    let Err(error) = saved else {
        return Ok(true);
    };
    let execution = &mut state.execution;
    report_feedback(terminal, events, screen, execution, "checkpoint", &error).await?;
    Ok(false)
}

async fn reference_request(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    state: &mut session::Session,
    draft: String,
    id: &str,
) -> Result<Option<Request>, Error> {
    if !sendable(terminal, events, screen, state).await? {
        restore(screen, draft);
        return Ok(None);
    }
    let handoff = screen.views.handoff.clone();
    let location = (state.root.as_path(), state.project.as_str());
    let preparation = reference::prompt(location, &handoff, id, "");
    let execution = &mut state.execution;
    let message = match responsive(terminal, events, screen, execution, preparation).await? {
        Ok(prompt) => prompt,
        Err(error) => {
            report_feedback(terminal, events, screen, execution, "reference", &error).await?;
            return Ok(None);
        }
    };
    let saved = save_current(terminal, events, screen, state).await?;
    if !saved || matches!(screen.flow, Flow::Exit) {
        return Ok(None);
    }
    let fresh = Conversation::default();
    let transition = session::Transition::Switch;
    let switched = reset(terminal, events, screen, state, fresh, transition).await?;
    if !switched || matches!(screen.flow, Flow::Exit) {
        return Ok(None);
    }
    let request = Request::Message(message);
    let sent = Some(request);
    Ok(sent)
}

async fn summary_request(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    state: &mut session::Session,
) -> Result<Option<Request>, Error> {
    if !provider_settled(terminal, events, screen, &mut state.execution).await? {
        return Ok(None);
    }
    session::delivery(&state.execution, session::Transition::Handoff).await;
    let Some(mut foreground) =
        retire_workers(terminal, events, screen, &mut state.execution, "checkpoint").await?
    else {
        return Ok(None);
    };
    let file = screen.views.handoff.clone();
    let handlers = screen.views.handlers.clone();
    let preparation = prepare_summary(state, &file, &handlers);
    match responsive(terminal, events, screen, &mut foreground, preparation).await? {
        Ok(_) if matches!(screen.flow, Flow::Exit) => Ok(None),
        Ok(request) => {
            let next = Some(request);
            Ok(next)
        }
        Err(notice) => {
            show_text(screen, &notice);
            Ok(None)
        }
    }
}

async fn attend<T>(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    foreground: &mut session::Execution,
    mut task: std::pin::Pin<&mut (impl std::future::Future<Output = T> + ?Sized)>,
) -> Result<Option<T>, Error> {
    loop {
        paint(terminal, screen, foreground)?;
        let message = tokio::select! {
            result = &mut task => {
                let finished = Some(result);
                return Ok(finished);
            }
            result = input(events, screen, foreground, None) => result?,
        };
        match effect(screen, foreground, None, message).await? {
            Outcome::Refresh | Outcome::End(_) => {}
            Outcome::Exit => {
                begin_exit(terminal, screen)?;
                return Ok(None);
            }
            Outcome::Submit(submission) => enqueue(screen, submission),
        }
    }
}

async fn responsive<T>(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    foreground: &mut session::Execution,
    task: impl std::future::Future<Output = T>,
) -> Result<T, Error> {
    let mut preparation = std::pin::pin!(task);
    let pinned = preparation.as_mut();
    match attend(terminal, events, screen, foreground, pinned).await {
        Ok(Some(result)) => Ok(result),
        Ok(None) => {
            let settled = preparation.await;
            Ok(settled)
        }
        Err(error) => {
            let settled = preparation.await;
            drop(settled);
            Err(error)
        }
    }
}

async fn retire_workers(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    execution: &mut session::Execution,
    failure: &str,
) -> Result<Option<session::Execution>, Error> {
    match session::retire(execution) {
        Ok(foreground) => {
            let retired = Some(foreground);
            Ok(retired)
        }
        Err(error) => {
            report_feedback(terminal, events, screen, execution, failure, &error).await?;
            Ok(None)
        }
    }
}

async fn prepare_summary(
    state: &mut session::Session,
    file: &std::path::Path,
    handlers: &std::path::Path,
) -> Result<Request, String> {
    if let Err(error) = session::finish_workers(state).await {
        let notice = feedback(handlers, "checkpoint", &error).await;
        return Err(notice);
    }
    let ids = session::running_jobs(&state.execution).await;
    let jobs = format!("{ids:?}");
    let path = Some(file);
    let result = hooks::policy(path, Extension::Handoff, "summary-prompt", &[&jobs]).await;
    let error = match result {
        Ok(Some(prompt)) if !prompt.trim().is_empty() => {
            let request = Request::Summarize(prompt);
            return Ok(request);
        }
        Ok(_) => Error::Policy("missing summary prompt"),
        Err(reason) => Error::Policy(reason),
    };
    let notice = feedback(handlers, "handoff", &error).await;
    Err(notice)
}

async fn reset(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    state: &mut session::Session,
    mut conversation: Conversation,
    transition: session::Transition,
) -> Result<bool, Error> {
    let load = load_instructions(&screen.views);
    let snapshot = match responsive(terminal, events, screen, &mut state.execution, load).await? {
        Ok(_) if matches!(screen.flow, Flow::Exit) => return Ok(false),
        Ok(value) => value,
        Err(error) => {
            report_feedback(
                terminal,
                events,
                screen,
                &mut state.execution,
                "reset",
                &error,
            )
            .await?;
            return Ok(false);
        }
    };
    conversation.instructions = snapshot;
    let Some(mut foreground) =
        retire_workers(terminal, events, screen, &mut state.execution, "reset").await?
    else {
        return Ok(false);
    };
    let replacement = session::replace(state, conversation, transition);
    let replacement = Box::pin(replacement);
    let result = responsive(terminal, events, screen, &mut foreground, replacement).await?;
    if let Err(error) = result {
        report_feedback(
            terminal,
            events,
            screen,
            &mut state.execution,
            "reset",
            &error,
        )
        .await?;
        return Ok(false);
    }
    extensions::reset_options(&mut screen.views.settings);
    ui::update(&mut screen.model, ui::Message::Reset);
    let session = ui::Message::Session(&state.id);
    ui::update(&mut screen.model, session);
    Ok(true)
}

fn replay_session(
    terminal: &mut Render<'_>,
    screen: &mut Screen,
    conversation: &Conversation,
) -> Result<(), Error> {
    let records = &conversation.journal.requests;
    let usage = ui::Message::RestoredUsage(conversation.last_input_tokens, records);
    ui::update(&mut screen.model, usage);
    let history = &conversation.history;
    let start = history
        .iter()
        .rposition(|item| item.get("role").and_then(serde_json::Value::as_str) == Some("user"));
    let (older, recent) = match start {
        Some(index) => history.split_at(index),
        None => history.split_at(0),
    };
    let internal = extensions::text(&mut screen.views.interface, &["internal-role"]);
    let latest = ui::Message::Replay(recent, &internal);
    ui::update(&mut screen.model, latest);
    terminal(screen, false)?;
    if !older.is_empty() {
        let previous = ui::Message::Replay(older, &internal);
        ui::update(&mut screen.model, previous);
        terminal(screen, false)?;
    }
    let items = tool_log::view(conversation);
    let tools = ui::Message::ToolHistory(&items);
    ui::update(&mut screen.model, tools);
    let operations = ui::Message::ToolOperations(&conversation.journal.operations);
    ui::update(&mut screen.model, operations);
    Ok(())
}

async fn startup(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    root: &std::path::Path,
    project: &str,
    opening: &sessions::Opening,
) -> Result<Conversation, Error> {
    screen.views.config_loading = true;
    let mut preparation = extensions::initialization(&screen.views.config);
    let mut foreground = session::execution(false);
    let pinned = preparation.as_mut();
    let Some(prepared) = attend(terminal, events, screen, &mut foreground, pinned).await? else {
        let conversation = Conversation::default();
        return Ok(conversation);
    };
    extensions::initialized(&mut screen.views.config, prepared?);
    screen.views.config_loading = false;
    screen.views.config_recovering = extensions::failure(&screen.views.config).is_some();
    let enabled = extensions::text(&mut screen.views.config, &[]) == "true";
    let spinner = ui::Message::Spinner(enabled);
    ui::update(&mut screen.model, spinner);
    let mut conversation = Conversation::default();
    if let sessions::Opening::Exact(id) = opening {
        let loading = sessions::exact(root, project, id);
        conversation = responsive(terminal, events, screen, &mut foreground, loading).await??;
        replay_session(terminal, screen, &conversation)?;
    }
    if matches!(opening, sessions::Opening::Latest) {
        let loading = sessions::resume(root, project);
        let result = responsive(terminal, events, screen, &mut foreground, loading).await?;
        if matches!(screen.flow, Flow::Exit) {
            return Ok(conversation);
        }
        match result {
            Ok(saved) => {
                conversation = saved;
                replay_session(terminal, screen, &conversation)?;
            }
            Err(error) => {
                if !matches!(error, sessions::Error::NotFound) {
                    let failure = Error::Sessions(error);
                    return Err(failure);
                }
                let notice = feedback(&screen.views.handlers, "startup", &error).await;
                show_text(screen, &notice);
            }
        }
    }
    let selection = match opening {
        sessions::Opening::Reference(id) => Some(("reference-command", id)),
        sessions::Opening::Resume(id) => Some(("resume-command", id)),
        sessions::Opening::Exact(_) | sessions::Opening::Fresh | sessions::Opening::Latest => None,
    };
    if let Some((event, id)) = selection {
        let command = extensions::text(&mut screen.views.interface, &[event]);
        let message = format!("{command} {id}");
        enqueue(screen, message);
    }
    let ready = provider_settled(terminal, events, screen, &mut foreground).await?;
    if matches!(screen.flow, Flow::Exit) {
        return Ok(conversation);
    }
    screen.views.config_recovering = !ready;
    let loading = load_instructions(&screen.views);
    conversation.instructions =
        responsive(terminal, events, screen, &mut foreground, loading).await??;
    Ok(conversation)
}

fn route_message<'draft>(
    screen: &mut Screen,
    draft: &'draft str,
) -> (String, &'draft str, &'draft str) {
    let raw = draft.trim();
    let (name, args) = match raw.split_once(char::is_whitespace) {
        Some((name, args)) => (name, args.trim()),
        None => (raw, ""),
    };
    let route = if name.starts_with('/') {
        extensions::text(&mut screen.views.builtins, &[name, args])
    } else {
        "send".to_owned()
    };
    (route, name, args)
}

fn locations(
    extensions_dir: Option<std::path::PathBuf>,
    port: Option<u16>,
) -> Result<(std::path::PathBuf, std::path::PathBuf, String), Error> {
    let directory = config::directory()?;
    let root = sessions::root(&directory);
    let extensions = match extensions_dir {
        Some(path) => path,
        None => directory,
    };
    let project = match port {
        None => config::project()?,
        Some(value) => format!("fixture-{value}"),
    };
    Ok((root, extensions, project))
}
fn draw_initial(resume: bool, terminal: &mut Render<'_>, screen: &mut Screen) -> Result<(), Error> {
    if resume {
        terminal(screen, true)?;
    }
    Ok(())
}

fn show_turns(screen: &mut Screen, conversation: &Conversation) {
    if modal::managing(&screen.model.transcript.tools) {
        let turns = context::outline(conversation);
        let changed = ui::Message::ContextChanged(turns);
        ui::update(&mut screen.model, changed);
    }
}

async fn save_selection(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    state: &mut session::Session,
) -> Result<Option<String>, Error> {
    let saving = session::checkpoint(
        &state.root,
        &state.project,
        &state.id,
        &mut state.conversation,
    );
    let saved = responsive(terminal, events, screen, &mut state.execution, saving).await?;
    let Err(error) = saved else {
        return Ok(None);
    };
    let warning = feedback(&screen.views.handlers, "selection", &error).await;
    let failure = Some(warning);
    Ok(failure)
}

async fn edits_restricted(screen: &mut Screen) -> bool {
    let provider = extensions::active(&screen.views.settings);
    let directory = screen.views.handlers.parent();
    let notice = match crate::handoff::restriction(directory, &provider, "edit").await {
        Ok(None) => return false,
        Ok(Some(reason)) => reason,
        Err(error) => error.to_string(),
    };
    show_text(screen, &notice);
    true
}

async fn apply_selections(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    state: &mut session::Session,
) -> Result<bool, Error> {
    let selections = modal::selections(&screen.model.transcript.tools);
    if selections.is_empty() || edits_restricted(screen).await {
        return Ok(false);
    }
    let completed = context::turns(&state.conversation);
    for (turn, include) in selections {
        context::select(&mut state.conversation, turn, include, completed);
    }
    show_turns(screen, &state.conversation);
    if let Some(warning) = save_selection(terminal, events, screen, state).await? {
        let failed = ui::Message::ContextFailed(warning);
        ui::update(&mut screen.model, failed);
    }
    Ok(true)
}

async fn handle_context(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    state: &mut session::Session,
    command: Command,
    args: &str,
) -> Result<bool, Error> {
    if matches!(command, Command::Context | Command::Omit | Command::Restore)
        && edits_restricted(screen).await
    {
        return Ok(true);
    }
    let previous = state.conversation.omitted.clone();
    if let Some(notice) = context_command(
        &screen.views.handlers,
        &screen.views.settings,
        &mut state.conversation,
        command,
        args,
        &screen.model.metrics,
    )
    .await
    {
        show_text(screen, &notice);
        if previous != state.conversation.omitted {
            let failure = save_selection(terminal, events, screen, state).await?;
            if let Some(warning) = failure {
                show_text(screen, &warning);
            }
        }
        return Ok(true);
    }
    Ok(false)
}

async fn instructions_recovered(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    state: &mut session::Session,
) -> Result<bool, Error> {
    if !screen.views.config_recovering {
        return Ok(true);
    }
    let load = load_instructions(&screen.views);
    match responsive(terminal, events, screen, &mut state.execution, load).await? {
        Ok(snapshot) => {
            state.conversation.instructions = snapshot;
            screen.views.config_recovering = false;
        }
        Err(error) => {
            let execution = &mut state.execution;
            report_feedback(terminal, events, screen, execution, "reload", &error).await?;
        }
    }
    let ready = !screen.views.config_recovering && !matches!(screen.flow, Flow::Exit);
    Ok(ready)
}

async fn sendable(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    state: &mut session::Session,
) -> Result<bool, Error> {
    if !provider_settled(terminal, events, screen, &mut state.execution).await? {
        return Ok(false);
    }
    instructions_recovered(terminal, events, screen, state).await
}

async fn handle_draft(
    events: &mut Input<'_>,
    screen: &mut Screen,
    state: &mut session::Session,
    submitted: String,
    terminal: &mut Render<'_>,
) -> Result<Option<Request>, Error> {
    let commands = screen.views.commands.clone();
    let alias = command_alias(commands, submitted);
    let draft = match responsive(terminal, events, screen, &mut state.execution, alias).await? {
        _ if matches!(screen.flow, Flow::Exit) => return Ok(None),
        Alias::Draft(expanded) => expanded,
        Alias::Notice(notice) => {
            show_text(screen, &notice);
            return Ok(None);
        }
    };
    let (route, name, args) = route_message(screen, &draft);
    let command: Command = clap::ValueEnum::from_str(&route, false).map_err(io::Error::other)?;
    if command == Command::Send && !sendable(terminal, events, screen, state).await? {
        restore(screen, draft);
        return Ok(None);
    }
    if instruction_command(terminal, events, screen, state, command).await?
        || handle_context(terminal, events, screen, state, command, args).await?
        || local_action((command, &route, name, args), state, screen).await?
    {
        return Ok(None);
    }
    let arguments = args.to_owned();
    let message = (draft, command, arguments, route);
    let task = session_action(events, terminal, message, screen, state);
    Box::pin(task).await
}

#[tracing::instrument]
pub async fn run(
    port: Option<u16>,
    extensions_dir: Option<std::path::PathBuf>,
    opening: sessions::Opening,
) -> Result<(), Error> {
    let mut terminal = ratatui::try_init()?;
    let result = async {
        crossterm::execute!(
            io::stdout(),
            event::EnableMouseCapture,
            event::EnableBracketedPaste,
            event::PushKeyboardEnhancementFlags(
                event::KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
            )
        )?;
        let mut events = event::EventStream::new();
        let hyperlinks = !matches!(std::env::var("TERM").as_deref(), Ok("dumb" | "linux"));
        let mut render = |screen: &mut Screen, loading| {
            layout::enable_hyperlinks(&mut screen.views.conversation, hyperlinks);
            draw(&mut terminal, screen, loading)
        };
        let task = drive(&mut events, &mut render, port, extensions_dir, &opening);
        Box::pin(task).await
    }
    .await;
    let clear = herdr::clear();
    let cleanup = crossterm::execute!(
        io::stdout(),
        event::PopKeyboardEnhancementFlags,
        event::DisableMouseCapture,
        event::DisableBracketedPaste
    );
    let restore = ratatui::try_restore();
    let outcome = outcome::finish(result, clear, Error::Multiple);
    let commands = outcome::finish(outcome, cleanup, Error::Multiple);
    if let Some(id) = outcome::finish(commands, restore, Error::Multiple)? {
        writeln!(io::stdout(), "Session ID: {id}")?;
    }
    Ok(())
}

pub fn draw<B>(
    terminal: &mut ratatui::Terminal<B>,
    screen: &mut Screen,
    loading: bool,
) -> Result<(), Error>
where
    B: ratatui::backend::Backend,
    B::Error: Send + Sync + 'static,
{
    if let Some(dialog) = &screen.api_keys {
        let palette = extensions::text(&mut screen.views.theme, &[]);
        let colors = theme::parse(&palette)?;
        terminal
            .draw(|frame| api_keys::render(frame, dialog, &mut screen.views.prompt, &colors))
            .map_err(io::Error::other)?;
    } else if let Some(view) = &screen.log {
        let palette = extensions::text(&mut screen.views.theme, &[]);
        let colors = theme::parse(&palette)?;
        terminal
            .draw(|frame| log_view::render(frame, view, &colors))
            .map_err(io::Error::other)?;
    } else {
        let layout = view(terminal, &mut screen.views, &screen.model, loading)?;
        ui::update(&mut screen.model, layout);
    }
    Ok(())
}

fn mouse_message(
    screen: &mut Screen,
    mouse: event::MouseEvent,
) -> Result<ui::Message<'static>, Error> {
    let (kind, button) = match mouse.kind {
        event::MouseEventKind::Down(button) => ("press", button),
        event::MouseEventKind::Drag(button) => ("drag", button),
        event::MouseEventKind::Up(button) => ("release", button),
        event::MouseEventKind::ScrollDown | event::MouseEventKind::ScrollUp => {
            let lines = extensions::scroll_lines(&mut screen.views.mouse)?;
            let wheel = if mouse.kind == event::MouseEventKind::ScrollUp {
                editor::Wheel::Up(lines)
            } else {
                editor::Wheel::Down(lines)
            };
            let point = ratatui::layout::Position::new(mouse.column, mouse.row);
            let message = ui::Message::Wheel(wheel, point);
            return Ok(message);
        }
        event::MouseEventKind::Moved
        | event::MouseEventKind::ScrollLeft
        | event::MouseEventKind::ScrollRight => return Ok(ui::Message::Refresh),
    };
    let button = match button {
        event::MouseButton::Left => "left",
        event::MouseButton::Right => "right",
        event::MouseButton::Middle => "middle",
    };
    let flag = |modifier| {
        if mouse.modifiers.contains(modifier) {
            "true"
        } else {
            "false"
        }
    };
    let column = mouse.column.to_string();
    let row = mouse.row.to_string();
    let point = ratatui::layout::Position::new(mouse.column, mouse.row);
    let labelled = screen
        .model
        .scroll_label
        .is_some_and(|area| area.contains(point));
    let target = if labelled { "scroll-label" } else { "none" };
    let args = [
        kind,
        button,
        flag(event::KeyModifiers::CONTROL),
        flag(event::KeyModifiers::ALT),
        flag(event::KeyModifiers::SHIFT),
        modal::mode(&screen.model.transcript.tools),
        &column,
        &row,
        target,
    ];
    let request = extensions::text(&mut screen.views.mouse, &args);
    let message = match crate::selection::gesture(&request)? {
        crate::selection::Gesture::Latest => ui::Message::Latest,
        crate::selection::Gesture::Select(action) => ui::Message::Select(action, point),
    };
    Ok(message)
}

pub fn translate(screen: &mut Screen, event: event::Event) -> Result<ui::Message<'static>, Error> {
    let message = match event {
        event::Event::Key(key) if key.kind != event::KeyEventKind::Release => {
            return key_message(screen, key);
        }
        event::Event::Paste(text) => ui::Message::Paste(text),
        event::Event::Mouse(mouse) => return mouse_message(screen, mouse),
        event::Event::FocusGained | event::Event::FocusLost | event::Event::Key(_) => {
            ui::Message::Refresh
        }
        event::Event::Resize(..) => {
            let origin = ratatui::layout::Position::ORIGIN;
            ui::Message::Select(crate::selection::Action::Cancel, origin)
        }
    };
    Ok(message)
}

fn paint(
    terminal: &mut Render<'_>,
    screen: &mut Screen,
    execution: &mut session::Execution,
) -> Result<(), Error> {
    let registry = session::registry(execution);
    let reserve = crate::jobs::reserve(&registry);
    let hooks = hooks::activity(reserve);
    screen.model.hook = crate::hook_activity::snapshot(hooks);
    let detailed = modal::shows_workers(&screen.model.transcript.tools);
    let activity = session::activity(execution, detailed);
    let snapshot = activity.now_or_never();
    let counted = snapshot.is_some();
    if let Some(snapshot) = snapshot {
        let message = ui::Message::Activity(snapshot);
        ui::update(&mut screen.model, message);
    }
    let state = ui::reported(&screen.model);
    if crate::config::herdr() && (counted || state == State::Working) {
        let mode = input_mode(&screen.model);
        let now = tokio::time::Instant::now();
        let armed = armed_action(&screen.model, now);
        let report = extensions::herdr_report(&mut screen.views.interface, mode, armed, state)?;
        herdr::publish(&mut screen.views.reporter, report)?;
    }
    terminal(screen, false)
}

fn roster_command(screen: &mut Screen, message: &str) -> bool {
    let command = message.trim();
    command.starts_with('/')
        && command == extensions::text(&mut screen.views.interface, &["roster-command"])
}

fn extension_command(screen: &mut Screen, message: &str) -> bool {
    let (route, _, _) = route_message(screen, message);
    let command: Result<Command, String> = clap::ValueEnum::from_str(&route, false);
    command.is_ok_and(|known| known == Command::Extension)
}

async fn show_roster(screen: &mut Screen, execution: &mut session::Execution) {
    let activity = session::activity(execution, true).await;
    let entries = activity
        .workers
        .into_iter()
        .map(|worker| worker.arguments)
        .collect();
    let roster = serde_json::Value::Array(entries).to_string();
    let commands = screen.views.commands.as_path();
    let source = Some(commands);
    let result = hooks::policy(source, Extension::Commands, "subagent-report", &[&roster]).await;
    match result {
        Ok(Some(text)) => show_text(screen, &text),
        Ok(None) => show_text(screen, "commands.scm: expected a subagent report"),
        Err(reason) => show_text(screen, &format!("commands.scm: {reason}")),
    }
}

async fn effect(
    screen: &mut Screen,
    execution: &mut session::Execution,
    turn: Option<&mut session::Turn<'_>>,
    message: ui::Message<'_>,
) -> Result<Outcome, Error> {
    let paused = turn.is_some() && ui::paused(&screen.model);
    let outcome = match ui::update(&mut screen.model, message) {
        ui::Effect::SelectModel(action) => {
            let name = editor::selection_name(&action);
            let idle = turn.is_none();
            match extensions::select(&mut screen.views.settings, name, idle) {
                Ok((changed, notice)) => {
                    if changed {
                        let provider = extensions::active(&screen.views.settings);
                        let context = extensions::model_details(&screen.views.settings).context;
                        session::select_model(execution, &provider, context);
                        selection_changed(screen);
                    }
                    if let Some(text) = notice {
                        show_text(screen, &text);
                    }
                }
                Err(error) => {
                    let reason = error.to_string();
                    show_text(screen, &reason);
                }
            }
            Outcome::Refresh
        }
        ui::Effect::Copy(text) => {
            log_view::clipboard(&text)?;
            Outcome::Refresh
        }
        ui::Effect::None => Outcome::Refresh,
        ui::Effect::End(completed) => Outcome::End(completed),
        ui::Effect::JobNotice { shown, text } => {
            report_job(screen, shown, text);
            Outcome::Refresh
        }
        ui::Effect::Queue(message)
        | ui::Effect::Dispatch(Action::Steer(message) | Action::Submit(message))
            if roster_command(screen, &message) =>
        {
            show_roster(screen, execution).await;
            Outcome::Refresh
        }
        ui::Effect::Queue(message)
        | ui::Effect::Dispatch(Action::Steer(message) | Action::Submit(message))
            if paused && extension_command(screen, &message) =>
        {
            let (_, name, arguments) = route_message(screen, &message);
            session::command(execution, name, arguments);
            Outcome::Refresh
        }
        ui::Effect::Queue(message) => {
            enqueue(screen, message);
            Outcome::Refresh
        }
        ui::Effect::Mouse(native) => {
            if native {
                crossterm::execute!(io::stdout(), event::DisableMouseCapture)?;
            } else {
                crossterm::execute!(io::stdout(), event::EnableMouseCapture)?;
            }
            Outcome::Refresh
        }
        ui::Effect::StopJobs => {
            session::stop_jobs(execution).await;
            Outcome::Refresh
        }
        ui::Effect::StopWorkers => {
            session::stop_workers(execution);
            Outcome::Refresh
        }
        ui::Effect::Dispatch(action @ Action::Steer(_)) if turn.is_some() => {
            start_input_hook(screen, execution);
            dispatch(screen, turn, action)
        }
        ui::Effect::Dispatch(action) => dispatch(screen, turn, action),
    };
    Ok(outcome)
}

fn dispatch(screen: &mut Screen, turn: Option<&mut session::Turn<'_>>, action: Action) -> Outcome {
    match action {
        Action::Exit if turn.is_none() => return Outcome::Exit,
        Action::Cancel | Action::Exit => {
            screen.views.input_hook = None;
            screen.views.stop_hook = None;
            if turn.is_some() {
                let notice = extensions::text(&mut screen.views.interface, &["cancelled"]);
                let cancelled = ui::Message::Cancelled(notice);
                ui::update(&mut screen.model, cancelled);
                return Outcome::End(ui::TurnOutcome::Cancelled);
            }
        }
        Action::Submit(message) if turn.is_none() => return Outcome::Submit(message),
        Action::Submit(message) => restore(screen, message),
        Action::Steer(message) => {
            if let Some(active) = turn {
                screen.flow = Flow::Steered;
                let queued = ui::Message::Queue(&message);
                ui::update(&mut screen.model, queued);
                session::steer(active, message);
            } else {
                restore(screen, message);
            }
        }
        Action::Refresh => {}
    }
    Outcome::Refresh
}

fn apply_ready(screen: &mut Screen, turn: &mut session::Turn<'_>) {
    session::drain_ready(turn, |delta| {
        let update = session::Event::Update(delta);
        let message = ui::Message::Agent(update);
        ui::update(&mut screen.model, message);
    });
}

pub async fn present(
    terminal: &mut Render<'_>,
    screen: &mut Screen,
    events: &mut Input<'_>,
    turn: &mut session::Turn<'_>,
    execution: &mut session::Execution,
) -> Result<ui::TurnOutcome, Error> {
    let period = Duration::from_millis(100);
    let mut animation = tokio::time::interval(period);
    animation.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        paint(terminal, screen, execution)?;
        let message = tokio::select! {
            _tick = animation.tick(), if screen.model.spinner_enabled => ui::Message::Animate,
            result = input(events, screen, execution, Some(turn)) => result?,
        };
        let updated = matches!(message, ui::Message::Agent(session::Event::Update(_)));
        if !updated {
            apply_ready(screen, turn);
        }
        let active = Some(&mut *turn);
        if let Outcome::End(completed) = effect(screen, execution, active, message).await? {
            return Ok(completed);
        }
        if updated {
            apply_ready(screen, turn);
        }
    }
}

async fn capture_notices(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    state: &mut session::Session,
) -> Result<bool, Error> {
    if session::collect_notices(state) {
        let persistence = session::checkpoint(
            &state.root,
            &state.project,
            &state.id,
            &mut state.conversation,
        );
        responsive(terminal, events, screen, &mut state.execution, persistence).await??;
    }
    let pending = session::acknowledge_notices(&mut state.execution).await;
    Ok(pending)
}

async fn next_message(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    state: &mut session::Session,
) -> Result<Option<Submission>, Error> {
    let mut action = match std::mem::replace(&mut screen.flow, Flow::Idle) {
        Flow::Deciding(task) => Some(task),
        Flow::Continuation(summary) => {
            let request = Request::Continue(summary);
            let queued = Submission::Prepared(request);
            let submission = Some(queued);
            return Ok(submission);
        }
        Flow::Exit | Flow::Idle | Flow::Steered => None,
    };
    reload_provider(screen);
    show_turns(screen, &state.conversation);
    loop {
        if action.is_none() {
            let applied = apply_selections(terminal, events, screen, state).await?;
            if matches!(screen.flow, Flow::Exit) {
                return Ok(None);
            }
            if applied {
                continue;
            }
            if !extensions::loading(&screen.views.settings)
                && let Some(message) = screen.submissions.pop_front()
            {
                let taken = ui::Message::Dequeue(&message);
                ui::update(&mut screen.model, taken);
                let draft = Submission::Draft(message);
                let next = Some(draft);
                return Ok(next);
            }
            let captured = capture_notices(terminal, events, screen, state).await;
            if matches!(screen.flow, Flow::Exit) {
                return Ok(None);
            }
            match captured {
                Ok(_)
                    if !screen.submissions.is_empty()
                        && !extensions::loading(&screen.views.settings) =>
                {
                    continue;
                }
                Ok(true) if provider_ready(screen) => {
                    let request = Request::WorkerNotice;
                    let prepared = Submission::Prepared(request);
                    let notice = Some(prepared);
                    return Ok(notice);
                }
                Ok(_) => {}
                Err(error) => {
                    report_feedback(
                        terminal,
                        events,
                        screen,
                        &mut state.execution,
                        "save",
                        &error,
                    )
                    .await?;
                    if matches!(screen.flow, Flow::Exit) {
                        return Ok(None);
                    }
                }
            }
        }
        let execution = &mut state.execution;
        paint(terminal, screen, execution)?;
        let message = tokio::select! {
            biased;
            result = async { match action.as_mut() {
                Some(task) => task.await,
                None => std::future::pending().await,
            }}, if !extensions::loading(&screen.views.settings) => {
                action = None;
                match result {
                    Ok(Some(submission)) => return Ok(Some(submission)),
                    Ok(None) => start_stop_hook(screen, execution),
                    Err(error) => {
                        report_feedback(terminal, events, screen, execution, "handoff", &error).await?;
                        if matches!(screen.flow, Flow::Exit) {
                            return Ok(None);
                        }
                    }
                }
                continue;
            }
            result = input(events, screen, execution, None) => result?,
        };
        match effect(screen, execution, None, message).await? {
            Outcome::Refresh | Outcome::End(_) => {}
            Outcome::Exit => {
                begin_exit(terminal, screen)?;
                return Ok(None);
            }
            Outcome::Submit(message) => enqueue(screen, message),
        }
    }
}

fn start_input_hook(screen: &mut Screen, execution: &session::Execution) {
    screen.views.stop_hook = None;
    let hook = notification(screen, execution, "on_input");
    screen.views.input_hook = Some(hook);
}

fn notification(
    screen: &Screen,
    execution: &session::Execution,
    event: &'static str,
) -> Notification {
    let file = screen.views.handlers.clone();
    let registry = session::registry(execution);
    Box::pin(async move {
        let reserve = crate::jobs::reserve(&registry);
        crate::lifecycle::notify(reserve, &file, event).await
    })
}

fn start_stop_hook(screen: &mut Screen, execution: &session::Execution) {
    let hook = notification(screen, execution, "on_stop");
    screen.views.stop_hook = Some(hook);
}

fn hook_feedback(screen: &mut Screen, notice: Option<String>) {
    if let Some(text) = notice {
        show_text(screen, &text);
    }
}

async fn hook_update(
    activity: &crate::hook_activity::Activity,
    shown: Option<crate::hook_activity::Status>,
    input: &mut Option<Notification>,
    stop: &mut Option<Notification>,
) -> Option<String> {
    let (event, hook) = if input.is_some() {
        ("on_input", input)
    } else {
        ("on_stop", stop)
    };
    tokio::select! {
        () = crate::hook_activity::changed(activity, shown) => None,
        result = requested(hook.as_mut()) => {
            *hook = None;
            match result {
                Ok(_) => None,
                Err(error) => {
                    let notice = format!("{event}: {error}");
                    Some(notice)
                }
            }
        }
    }
}

fn display_request(screen: &mut Screen, request: &Request) -> Option<String> {
    let message = match request {
        Request::Message(message) | Request::Summarize(message) | Request::Continue(message) => {
            message
        }
        Request::Compact | Request::WorkerNotice => return None,
    };
    let sending = ui::Message::Sending(message);
    ui::update(&mut screen.model, sending);
    if matches!(request, Request::Continue(_)) {
        return None;
    }
    let draft = message.clone();
    Some(draft)
}

fn submit_request(
    state: &mut session::Session,
    request: &Request,
    draft: Option<String>,
) -> Option<session::Checkpoint> {
    let checkpoint = session::submit(state, draft);
    if matches!(request, Request::Compact) {
        let compact = context::Compact::default();
        state.conversation.compact = Some(compact);
        return None;
    }
    checkpoint
}

async fn recover_summary(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    state: &mut session::Session,
    failure: crate::diagnostics::Failure,
    reader: &str,
) -> Result<Option<String>, Error> {
    if config::options().no_session {
        return Ok(None);
    }
    let Some(id) = state.conversation.saved_id.as_deref() else {
        return Ok(None);
    };
    let file = screen.views.handoff.clone();
    let ids = session::running_jobs(&state.execution).await;
    let jobs = format!("{ids:?}");
    let category = crate::diagnostics::failure_name(failure);
    let args = [category, id, reader, &jobs];
    let file = file.as_path();
    let path = Some(file);
    let policy = hooks::policy(path, Extension::Handoff, "recover-summary", &args);
    let execution = &mut state.execution;
    match responsive(terminal, events, screen, execution, policy).await? {
        Ok(prompt) => Ok(prompt),
        Err(reason) => {
            let error = Error::Policy(reason);
            report_feedback(terminal, events, screen, execution, "handoff", &error).await?;
            Ok(None)
        }
    }
}

async fn after_reply(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    state: &mut session::Session,
    request: Request,
    outcome: ui::TurnOutcome,
) -> Result<Option<String>, Error> {
    let kind = match request {
        Request::Compact => "compact",
        Request::Continue(_) => "continuation",
        Request::Summarize(_) if matches!(screen.flow, Flow::Steered) => {
            report_feedback(
                terminal,
                events,
                screen,
                &mut state.execution,
                "steered",
                &"",
            )
            .await?;
            return Ok(None);
        }
        Request::Summarize(_) => {
            let handoff = transfer(terminal, events, screen, state, outcome);
            return Box::pin(handoff).await;
        }
        Request::Message(_) => "message",
        Request::WorkerNotice => "notice",
    };
    let ui::TurnOutcome::Completed(text) = outcome else {
        return Ok(None);
    };
    let file = screen.views.handoff.clone();
    let task: AgentAction = Box::pin(async move {
        let file = file.as_path();
        let path = Some(file);
        let content = text.trim();
        let result =
            hooks::policy(path, Extension::Handoff, "agent-action", &[kind, content]).await;
        agent_action(result)
    });
    screen.flow = Flow::Deciding(task);
    Ok(None)
}

async fn transfer(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    state: &mut session::Session,
    outcome: ui::TurnOutcome,
) -> Result<Option<String>, Error> {
    let (answer, notice) = match outcome {
        ui::TurnOutcome::Completed(text) => (Some(text), "transferred"),
        ui::TurnOutcome::StreamFailed { failure, reader } => {
            let prompt = recover_summary(terminal, events, screen, state, failure, &reader).await?;
            if matches!(screen.flow, Flow::Exit) {
                return Ok(None);
            }
            (prompt, "recovered")
        }
        ui::TurnOutcome::Cancelled | ui::TurnOutcome::Failed => (None, "summary"),
    };
    let response = answer
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty());
    let Some(summary) = response else {
        report_feedback(
            terminal,
            events,
            screen,
            &mut state.execution,
            "summary",
            &"",
        )
        .await?;
        return Ok(None);
    };
    let previous = state.id.clone();
    let fresh = Conversation {
        history: vec![serde_json::json!({"role":"user","content":summary})],
        ..Conversation::default()
    };
    if !reset(
        terminal,
        events,
        screen,
        state,
        fresh,
        session::Transition::Handoff,
    )
    .await?
    {
        return Ok(None);
    }
    report_feedback(
        terminal,
        events,
        screen,
        &mut state.execution,
        notice,
        &previous,
    )
    .await?;
    if matches!(screen.flow, Flow::Exit) {
        return Ok(None);
    }
    let message = summary.to_owned();
    let continuation = Some(message);
    Ok(continuation)
}

fn agent_action(result: Result<Option<String>, &'static str>) -> Result<Option<Submission>, Error> {
    let action = match result {
        Ok(None) => return Ok(None),
        Ok(Some(action)) => action,
        Err(reason) => {
            let error = Error::Policy(reason);
            return Err(error);
        }
    };
    let step = <SessionStep as clap::ValueEnum>::from_str(&action, false);
    if !matches!(step, Ok(SessionStep::Handoff)) {
        let error = Error::Policy("invalid agent action");
        return Err(error);
    }
    let submission = Some(Submission::Handoff);
    Ok(submission)
}

async fn select_request(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    state: &mut session::Session,
) -> Result<Selection, Error> {
    let request = match next_message(terminal, events, screen, state).await? {
        None => return Ok(Selection::Exit),
        Some(Submission::Prepared(request)) => Some(request),
        Some(Submission::Handoff) => summary_request(terminal, events, screen, state).await?,
        Some(Submission::Draft(draft)) => {
            let task = handle_draft(events, screen, state, draft, terminal);
            Box::pin(task).await?
        }
    };
    let selection = match request {
        Some(request) => Selection::Send(request),
        None => Selection::Idle,
    };
    Ok(selection)
}

pub async fn drive(
    events: &mut Input<'_>,
    terminal: &mut Render<'_>,
    port: Option<u16>,
    extensions_dir: Option<std::path::PathBuf>,
    opening: &sessions::Opening,
) -> Result<Option<String>, Error> {
    let (root, extensions, project) = locations(extensions_dir, port)?;

    let mut screen = new_screen(&extensions, port).await?;
    let resume = matches!(opening, sessions::Opening::Latest);
    draw_initial(resume, terminal, &mut screen)?;
    let policy = reqwest::redirect::Policy::none();
    let client = reqwest::Client::builder().redirect(policy).build()?;
    screen.views.status_context = Some((client.clone(), port));
    reload_provider(&mut screen);
    let conversation = startup(terminal, events, &mut screen, &root, &project, opening).await?;
    let mut state = session::new(root, project, conversation)?;
    let session = ui::Message::Session(&state.id);
    ui::update(&mut screen.model, session);
    let bus = screen.views.bus.clone();
    let role = extensions::role(&screen.views.settings);
    session::connect(&mut state, bus, role);
    let result = async {
        while !matches!(screen.flow, Flow::Exit) {
            if !matches!(screen.flow, Flow::Continuation(_)) {
                session::delivery(&state.execution, session::Transition::Switch).await;
            }
            session::activate(&mut state).await?;
            let request = match select_request(terminal, events, &mut screen, &mut state).await? {
                Selection::Exit => break,
                Selection::Idle => continue,
                Selection::Send(request) => request,
            };
            if matches!(request, Request::Compact | Request::Message(_)) {
                start_input_hook(&mut screen, &state.execution);
            }
            let draft = display_request(&mut screen, &request);
            let checkpoint = submit_request(&mut state, &request, draft);
            let work = (&mut state.conversation, &mut state.execution);
            let turn_kind = match &request {
                Request::Compact => "compact",
                Request::Summarize(_) => "summary",
                Request::Continue(_) => "continuation",
                Request::Message(_) => "message",
                Request::WorkerNotice => "notice",
            };
            let span = tracing::error_span!("turn", turn_kind);
            let result = run_turn(terminal, &mut screen, events, work, &client, port)
                .instrument(span)
                .await;
            let finished = matches!(&result, Ok(ui::TurnOutcome::Completed(_)));
            let pending = sessions::complete(&mut state.conversation);
            responsive(terminal, events, &mut screen, &mut state.execution, pending).await??;
            session::settle(&mut state, checkpoint, finished);
            let persistence = session::checkpoint(
                &state.root,
                &state.project,
                &state.id,
                &mut state.conversation,
            );
            let saved = responsive(
                terminal,
                events,
                &mut screen,
                &mut state.execution,
                persistence,
            )
            .await?;
            let completed = result?;
            if let Err(error) = saved {
                report_feedback(
                    terminal,
                    events,
                    &mut screen,
                    &mut state.execution,
                    "save",
                    &error,
                )
                .await?;
                continue;
            }
            if matches!(screen.flow, Flow::Exit) {
                break;
            }
            let settlement = after_reply(
                terminal,
                events,
                &mut screen,
                &mut state,
                request,
                completed,
            );
            if let Some(next) = Box::pin(settlement).await? {
                screen.flow = Flow::Continuation(next);
            }
        }
        Ok(())
    }
    .await;
    session::delivery(&state.execution, session::Transition::Switch).await;
    let cleanup = session::shutdown(&mut state).await;
    outcome::finish(result, cleanup, Error::Multiple)?;
    Ok(state.conversation.saved_id)
}
