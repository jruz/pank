use crate::capabilities::layout;
use crate::modal;
use crate::orchestration;
use crate::session;
use crate::ui;
use crate::{
    chat, config,
    context::{self, Conversation},
    instructions, sessions,
};
use crate::{
    editor::{self, Action, Binding},
    extensions::{self, Extension, Renderer, Settings},
    footer,
    herdr::{self, Reporter, State},
    theme,
};
use crossterm::event;
use futures_util::{FutureExt as _, StreamExt as _};
use ratatui::style::Stylize as _;
use std::{io, time::Duration};

#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum Destination {
    Chat,
    Tools,
}

#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum Command {
    Cache,
    Context,
    Instructions,
    Job,
    Jobs,
    New,
    Omit,
    Preview,
    Reload,
    Restore,
    Resume,
    Review,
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
    Checkpoint,
    Fresh,
    List,
    Prompt,
    Reset,
    Resume,
}

#[derive(Debug)]
enum Submission {
    Draft(String),
    WorkerNotice,
}

enum Outcome {
    End(bool),
    Exit,
    Refresh,
    Submit(String),
}

pub type Render<'driver> = dyn FnMut(&mut Screen, bool) -> Result<(), Error> + Send + 'driver;
pub type Input<'driver> =
    dyn futures_util::Stream<Item = io::Result<event::Event>> + Unpin + Send + 'driver;

struct DraftContext<'session, 'io> {
    client: &'session reqwest::Client,
    events: &'session mut Input<'io>,
    port: Option<u16>,
    terminal: &'session mut Render<'io>,
}

pub struct Screen {
    model: ui::Model,
    views: Views,
}

struct Views {
    activity: Renderer,
    bindings: Renderer,
    builtins: Renderer,
    commands: std::path::PathBuf,
    config: Renderer,
    facts: tokio::sync::watch::Receiver<serde_json::Value>,
    handlers: std::path::PathBuf,
    handoff: std::path::PathBuf,
    instructions: std::path::PathBuf,
    interface: Renderer,
    layout: Renderer,
    prompt: Renderer,
    refresh: tokio::time::Interval,
    reporter: Reporter,
    responses: Renderer,
    settings: Settings,
    snapshot: tokio::sync::watch::Sender<steel::rvals::SteelVal>,
    status: Renderer,
    theme: Renderer,
    tool_view: Renderer,
}

pub fn update(screen: &mut Screen, message: ui::Message<'_>) -> ui::Effect {
    ui::update(&mut screen.model, message)
}

fn show_text(screen: &mut Screen, text: &str) {
    let notice = ui::Message::Notice(text);
    ui::update(&mut screen.model, notice);
}

fn restore(screen: &mut Screen, draft: String) {
    let restore = ui::Message::Restore(draft);
    ui::update(&mut screen.model, restore);
}

pub async fn new_screen(extensions: &std::path::Path) -> io::Result<Screen> {
    let cwd = std::env::current_dir()?;
    let path = |extension| {
        let name = extensions::file(extension);
        extensions.join(name)
    };
    let interval = Duration::from_secs(2);
    let empty = steel::rvals::SteelVal::BoolV(false);
    let (snapshot, _) = tokio::sync::watch::channel(empty);
    let load = |extension| {
        let reader = snapshot.subscribe();
        let root = extensions.to_owned();
        async move {
            tokio::task::spawn_blocking(move || extensions::connected(&root, extension, reader))
                .await
                .map_err(io::Error::other)?
        }
    };
    let (
        activity,
        bindings,
        interface,
        builtins,
        config,
        layout,
        prompt,
        tool_view,
        responses,
        status,
        theme,
    ) = tokio::try_join!(
        load(Extension::Activity),
        load(Extension::Keybindings),
        load(Extension::Interface),
        load(Extension::Builtins),
        load(Extension::Config),
        load(Extension::Layout),
        load(Extension::Prompt),
        load(Extension::ToolView),
        load(Extension::Responses),
        load(Extension::Status),
        load(Extension::Theme),
    )?;
    let input = path(Extension::Facts);
    let facts = crate::facts::subscribe(input);
    let views = Views {
        facts,
        snapshot,
        refresh: tokio::time::interval(interval),
        activity,
        bindings,
        instructions: path(Extension::Instructions),
        interface,
        handlers: path(Extension::Tools),
        handoff: path(Extension::Handoff),
        builtins,
        commands: path(Extension::Commands),
        config,
        layout,
        prompt,
        tool_view,
        settings: extensions::settings(extensions)?,
        reporter: Reporter::default(),
        responses,
        status,
        theme,
    };
    let model = ui::init(&cwd);
    Ok(Screen { model, views })
}

async fn reload_provider(screen: &mut Screen) {
    if extensions::refresh(&mut screen.views.settings).await {
        ui::update(&mut screen.model, ui::Message::ProviderChanged);
    }
}

fn activity(views: &mut Views, model: &ui::Model) -> Vec<ratatui::text::Line<'static>> {
    let frame = if model.spinner_enabled {
        model.spinner.to_string()
    } else {
        String::new()
    };
    let count = model.processes.to_string();
    let agents = (usize::from(model.reviewing) + model.agents).to_string();
    let args = [ui::phase(model), &frame, &count, &agents];
    let rows = extensions::text(&mut views.activity, &args);
    rows.lines()
        .map(|row| {
            if let Some((name, text)) = row.split_once(' ')
                && let Ok(color) = name.parse::<ratatui::style::Color>()
            {
                let padded = format!(" {text}");
                return ratatui::text::Line::from(padded).fg(color);
            }
            let value = row.to_owned();
            ratatui::text::Line::from(value)
        })
        .collect()
}

async fn load_instructions(screen: &Screen) -> Result<instructions::Snapshot, Error> {
    let profile = extensions::profile(&screen.views.config)?;
    let snapshot = instructions::load(&profile, &screen.views.instructions).await?;
    Ok(snapshot)
}

async fn feedback(
    handlers: &std::path::Path,
    event: &str,
    detail: &(impl std::fmt::Display + Sync),
) -> String {
    let file = handlers.with_file_name("interface.scm");
    let file = file.as_path();
    let path = Some(file);
    let source = extensions::source(Extension::Interface);
    let detail = detail.to_string();
    let args = [event, &detail];
    match crate::hooks::policy(path, source, "feedback", &args).await {
        Ok(Some(value)) => value,
        other => format!("interface.scm: {other:?}"),
    }
}

async fn instruction_command(
    screen: &mut Screen,
    conversation: &mut Conversation,
    command: Command,
) -> bool {
    let notice = match command {
        Command::Instructions => instructions::report(&conversation.instructions),
        Command::Reload => match load_instructions(screen).await {
            Ok(snapshot) => {
                conversation.instructions = snapshot;
                let report = instructions::report(&conversation.instructions);
                feedback(&screen.views.handlers, "reloaded", &report).await
            }
            Err(error) => feedback(&screen.views.handlers, "reload", &error).await,
        },
        Command::Cache
        | Command::Workflow
        | Command::Context
        | Command::Job
        | Command::Jobs
        | Command::New
        | Command::Omit
        | Command::Preview
        | Command::Restore
        | Command::Resume
        | Command::Review
        | Command::Send
        | Command::Sessions
        | Command::StopJob
        | Command::Usage => return false,
    };
    show_text(screen, &notice);
    ui::update(&mut screen.model, ui::Message::Newline);
    true
}

async fn command_alias(screen: &mut Screen, draft: String) -> Option<String> {
    let command = draft.trim();
    if !command.starts_with('/') || command.contains('\n') {
        return Some(draft);
    }
    let source = extensions::source(Extension::Commands);
    let commands = screen.views.commands.as_path();
    let path = Some(commands);
    let args = [command];
    let result = crate::hooks::policy(path, source, "handle-command", &args).await;
    let notice = match result {
        Ok(None) => return Some(draft),
        Ok(Some(value)) if value.starts_with('/') => return Some(value),
        Ok(Some(value)) => value,
        Err(reason) => format!("commands.scm: {reason}"),
    };
    show_text(screen, &notice);
    ui::update(&mut screen.model, ui::Message::Newline);
    None
}

async fn context_command(
    handlers: &std::path::Path,
    conversation: &mut Conversation,
    command: Command,
    arguments: &str,
    metrics: &chat::Metrics,
) -> Option<String> {
    let mut words = arguments.split_whitespace();
    let include = match command {
        Command::Usage => {
            let path = Some(handlers);
            let report = chat::usage_report(conversation, metrics, path).await;
            return Some(report);
        }
        Command::Cache => {
            let report = chat::cache_report(metrics);
            return Some(report);
        }
        Command::Context => {
            let report = context::report(conversation);
            return Some(report);
        }
        Command::Omit => false,
        Command::Restore => true,
        Command::Workflow
        | Command::Instructions
        | Command::Job
        | Command::Jobs
        | Command::New
        | Command::Preview
        | Command::Reload
        | Command::Resume
        | Command::Review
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

fn status_args(model: &ui::Model, settings: &Settings) -> [String; 2] {
    let provider = extensions::active(settings);
    [provider.model.clone(), ui::phase(model).to_owned()]
}

fn status_line(views: &mut Views, model: &ui::Model) -> String {
    let args = status_args(model, &views.settings);
    let values = args.iter().map(String::as_str).collect::<Vec<_>>();
    extensions::text(&mut views.status, &values)
}

fn system_line(
    views: &mut Views,
    model: &ui::Model,
) -> Result<ratatui::text::Line<'static>, Error> {
    let mut hints = Vec::new();
    if model.exit_until.is_some() {
        let hint = extensions::text(&mut views.interface, &["exit"]);
        hints.push(hint);
    }
    let mut errors = Vec::new();
    if let Some(reason) = extensions::error(&views.settings) {
        let error = format!("Provider error: {reason}");
        errors.push(error);
    }
    for (renderer, label) in [
        (&views.activity, "Activity error"),
        (&views.builtins, "Builtins error"),
        (&views.bindings, "Keybindings error"),
        (&views.layout, "Layout error"),
        (&views.config, "Config error"),
        (&views.responses, "Responses error"),
        (&views.theme, "Theme error"),
        (&views.tool_view, "Tool view error"),
        (&views.status, "Status error"),
        (&views.prompt, "Prompt error"),
    ] {
        if extensions::failed(renderer) {
            let message = label.to_owned();
            errors.push(message);
        }
    }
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
    let mut line = ratatui::text::Line::default();
    for (messages, role) in [(hints, "hint-color"), (errors, "error-color")] {
        if messages.is_empty() {
            continue;
        }
        let name = extensions::text(&mut views.interface, &[role]);
        let color = name
            .parse::<ratatui::style::Color>()
            .map_err(io::Error::other)?;
        let separator = if line.width() == 0 { " " } else { " | " };
        let content = messages.join(" | ");
        let text = format!("{separator}{content}");
        let span = ratatui::text::Span::raw(text).fg(color);
        line.push_span(span);
    }
    Ok(line)
}

fn view(
    terminal: &mut ratatui::Terminal<impl ratatui::backend::Backend<Error: Send + Sync + 'static>>,
    views: &mut Views,
    model: &ui::Model,
    loading: bool,
) -> Result<ui::Message<'static>, Error> {
    let area = terminal.size().map_err(io::Error::other)?;
    let provider = extensions::active(&views.settings);
    let facts = crate::facts::snapshot(model, provider);
    let value = crate::capabilities::render::data(&facts);
    views.snapshot.send_replace(value);
    let rendered = extensions::text(&mut views.prompt, &[editor::draft(&model.editor)]);
    let settings = extensions::text(&mut views.layout, &[]);
    let spacing = theme::spacing(&settings)?;
    let boxed = area.height >= 4 && area.width >= 4;
    let border = if boxed { 2 } else { 0 };
    let available = area.width.saturating_sub(border);
    let maximum = available.saturating_sub(1).midpoint(0);
    let padding = if boxed { spacing.input.min(maximum) } else { 0 };
    let width = usize::from(available - padding * 2);
    let (content, caret, column) = editor::layout(&model.editor, &rendered, width);
    let rows = content.split('\n').count().max(caret + 1);
    let total = u16::try_from(rows)?;
    let cursor_x = u16::try_from(column)? + u16::from(boxed) + padding;
    let limit = area.height.midpoint(0).max(border + 1);
    let height = total.saturating_add(border).min(limit);
    let editor_offset = u16::try_from(caret + 1)?.saturating_sub(height - border);
    let cursor_y = u16::try_from(caret)? - editor_offset + u16::from(boxed);
    let palette = extensions::text(&mut views.theme, &[]);
    let colors = theme::parse(&palette)?;
    let frame_border = if boxed {
        let style = extensions::text(&mut views.interface, &["border"]);
        let kind = style.parse().map_err(io::Error::other)?;
        Some((padding, kind))
    } else {
        None
    };
    let prompt = layout::prompt(content, editor_offset, frame_border, &colors);
    let activity = activity(views, model);
    let count = activity.len();
    let activity_height = u16::try_from(count)?;
    let remaining = area.height.saturating_sub(height + 1 + activity_height);
    let reserved = spacing.activity.max(1);
    let gap = remaining.min(reserved);
    let line = status_line(views, model);
    let footer = footer::styled(&line);
    let lines = footer.height();
    let available_rows = remaining.saturating_sub(gap);
    let footer_height = u16::try_from(lines)?.min(available_rows);
    let order = extensions::text(&mut views.interface, &["rows"]);
    let rect = ratatui::layout::Rect::new(0, 0, area.width, area.height);
    let [body, system, above, editor, mut bar] =
        layout::regions(rect, &order, [gap, activity_height, height, footer_height])?;
    let system_line = system_line(views, model)?;
    bar.x += 1;
    bar.width = bar.width.saturating_sub(1);
    let mut scroll = model.transcript.scroll;
    let mut offset = model.transcript.tools.offset;
    terminal
        .draw(|frame| {
            if loading {
                let notice = extensions::text(&mut views.interface, &["loading"]);
                let loading_line = ratatui::text::Line::from(notice).fg(colors.accent);
                layout::paragraph(frame, body, loading_line);
            } else {
                crate::capabilities::layout::render(
                    frame,
                    body,
                    &model.transcript,
                    &mut scroll,
                    &colors,
                    &mut views.responses,
                    &spacing,
                );
            }
            layout::paragraph(frame, system, system_line);
            layout::paragraph(frame, above, activity);
            layout::paint(frame, editor, prompt);
            if cursor_x < editor.width
                && cursor_y < editor.height
                && !modal::open(&model.transcript.tools)
            {
                let position = (editor.x + cursor_x, editor.y + cursor_y);
                frame.set_cursor_position(position);
            }
            layout::paragraph(frame, bar, footer);
            if !loading {
                modal::render(
                    frame,
                    &model.transcript.tools,
                    &mut offset,
                    &colors,
                    &mut views.tool_view,
                    &mut views.interface,
                    &mut views.status,
                );
            }
        })
        .map_err(io::Error::other)?;
    let layout = ui::Message::Layout(scroll, offset);
    Ok(layout)
}

pub async fn input(
    events: &mut Input<'_>,
    screen: &mut Screen,
    execution: &mut session::Execution,
    turn: Option<&mut session::Turn<'_>>,
) -> Result<ui::Message<'static>, Error> {
    let prompt_args = [editor::draft(&screen.model.editor)];
    let args = status_args(&screen.model, &screen.views.settings);
    let status_args = args.iter().map(String::as_str).collect::<Vec<_>>();
    let deadline = screen.model.stop_until;
    let refresh = ui::Message::Refresh;
    let next = tokio::select! {
        result = session::poll(turn, execution) => {
            let event = ui::Message::Agent(result?);
            return Ok(event);
        },
        () = async { if let Some(time) = deadline {tokio::time::sleep_until(time).await;} }, if deadline.is_some() => {
            return Ok(ui::Message::StopExpired);
        },
        result = screen.views.facts.changed() => {
            result.map_err(io::Error::other)?;
            let facts = screen.views.facts.borrow_and_update().clone();
            let update = ui::Message::Facts(facts);
            return Ok(update);
        },
        _tick = screen.views.refresh.tick() => {
            if screen.model.state != State::Working {
                reload_provider(screen).await;
            }
            return Ok(refresh);
        },
        () = extensions::changed(&mut screen.views.config,&[]) => {
            let enabled = extensions::text(&mut screen.views.config, &[]) == "true";
            let spinner = ui::Message::Spinner(enabled);
            return Ok(spinner);
        },
        () = extensions::changed(&mut screen.views.activity,&["streaming","0","1","1"]) => return Ok(refresh),
        () = extensions::changed(&mut screen.views.builtins,&["probe", ""]) => return Ok(refresh),
        () = extensions::changed(&mut screen.views.bindings,&["Enter","false","false","false","chat","idle","sample","false","false"]) => return Ok(refresh),
        () = extensions::changed(&mut screen.views.interface,&["loading"]) => return Ok(refresh),
        () = extensions::changed(&mut screen.views.layout,&[]) => return Ok(refresh),
        () = extensions::changed(&mut screen.views.responses,&["sample", "80"]) => return Ok(refresh),
        () = extensions::changed(&mut screen.views.tool_view,&["compact"]) => return Ok(refresh),
        () = extensions::changed(&mut screen.views.theme,&[]) => return Ok(refresh),
        () = extensions::changed(&mut screen.views.status,&status_args) => return Ok(refresh),
        () = extensions::changed(&mut screen.views.prompt,&prompt_args) => return Ok(refresh),
        event = events.next() => event,
    };
    let event = next.ok_or(Error::Disconnected)??;
    translate(screen, event)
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
    let mode = modal::mode(&screen.model.transcript.tools);
    let draft = editor::draft(&screen.model.editor).trim();
    let character = matches!(key.code, event::KeyCode::Char(_)).to_string();
    let now = tokio::time::Instant::now();
    let armed = if screen.model.stop_until.is_some_and(|time| now < time) {
        if screen.model.stop_workers {
            "workers"
        } else {
            "jobs"
        }
    } else if screen.model.exit_until.is_some_and(|time| now < time) {
        "true"
    } else {
        "false"
    };
    let args = [
        name.as_str(),
        flag(event::KeyModifiers::CONTROL),
        flag(event::KeyModifiers::ALT),
        flag(event::KeyModifiers::SHIFT),
        mode,
        if screen.model.reviewing {
            "review"
        } else {
            ui::phase(&screen.model)
        },
        draft,
        &character,
        armed,
    ];
    let request = extensions::text(&mut screen.views.bindings, &args);
    let action = editor::binding(&request).map_err(io::Error::other)?;
    if matches!(
        action,
        Binding::Cancel
            | Binding::Interrupt
            | Binding::StopJobs
            | Binding::StopWorkers
            | Binding::ConfirmExit
            | Binding::Exit
    ) && key.kind != event::KeyEventKind::Press
    {
        return Ok(ui::Message::Refresh);
    }
    let pressed = ui::Key {
        binding: action,
        consume: request.starts_with("consume:"),
        name,
        now,
    };
    let message = ui::Message::Key(pressed);
    Ok(message)
}
fn invalid_action(screen: &mut Screen, file: &str, action: &str) {
    let notice = format!("{file}: invalid action {action}\n");
    show_text(screen, &notice);
}

async fn local_action(
    request: (Command, &str, &str),
    state: &mut session::Session,
    terminal: &mut Render<'_>,
    screen: &mut Screen,
    events: &mut Input<'_>,
    client: &reqwest::Client,
    port: Option<u16>,
) -> Result<bool, Error> {
    let (command, route, arguments) = request;
    match command {
        Command::Preview => {
            let directory = screen.views.handlers.parent();
            let card = chat::preview(directory, arguments).await;
            show_text(screen, &card);
            ui::update(&mut screen.model, ui::Message::Newline);
        }
        Command::Jobs | Command::Job | Command::StopJob => {
            let path = screen.views.handlers.with_file_name("agent.scm");
            let message = session::job_command(&state.execution, &path, route, arguments).await;
            show_text(screen, &message);
            ui::update(&mut screen.model, ui::Message::Newline);
        }
        Command::Review => {
            let heading = extensions::text(&mut screen.views.interface, &["review"]);
            show_text(screen, &heading);
            reply(terminal, screen, events, state, true, client, port).await?;
        }
        Command::Cache
        | Command::Workflow
        | Command::Context
        | Command::Instructions
        | Command::New
        | Command::Omit
        | Command::Reload
        | Command::Restore
        | Command::Resume
        | Command::Send
        | Command::Sessions
        | Command::Usage => return Ok(false),
    }
    Ok(true)
}

async fn provider_ready(screen: &mut Screen) -> bool {
    reload_provider(screen).await;
    extensions::error(&screen.views.settings).is_none()
}

pub async fn lifecycle(screen: &mut Screen, event: &str, detail: &str) {
    let extension = Extension::Lifecycle;
    let file = extensions::file(extension);
    let path = screen.views.handlers.with_file_name(file);
    let source = extensions::source(extension);
    let args = [event, detail];
    let result = crate::hooks::invoke(&path, source, "on-event", &args).await;
    report_hook(screen, event, detail, result);
}

fn report_hook(
    screen: &mut Screen,
    event: &str,
    detail: &str,
    result: Result<Option<String>, &'static str>,
) {
    let file = extensions::file(Extension::Lifecycle);
    let destination = extensions::text(&mut screen.views.interface, &[event]);
    let target: Destination = match clap::ValueEnum::from_str(&destination, false) {
        Ok(target) => target,
        Err(reason) => {
            show_text(screen, &reason);
            return;
        }
    };
    let line = match result {
        Ok(None) => return,
        Ok(Some(text)) if matches!(target, Destination::Tools) => {
            let tool = ui::Message::ToolNotice(text);
            ui::update(&mut screen.model, tool);
            return;
        }
        Ok(Some(text)) => format!("\n{text}\n"),
        Err(error) => format!("\n{file}: {error} ({event}: {detail})\n"),
    };
    show_text(screen, &line);
}

async fn reply(
    terminal: &mut Render<'_>,
    screen: &mut Screen,
    events: &mut Input<'_>,
    state: &mut session::Session,
    reviewing: bool,
    client: &reqwest::Client,
    port: Option<u16>,
) -> Result<bool, Error> {
    let end = if reviewing { "review_end" } else { "agent_end" };
    let request = (!reviewing).then_some(&mut state.conversation);
    let result = run_turn(
        terminal,
        screen,
        events,
        (request, &mut state.execution),
        client,
        port,
    )
    .await;
    ui::update(&mut screen.model, ui::Message::EndReview);
    let outcome = match &result {
        Err(error) => {
            tracing::error!(%error);
            "error"
        }
        Ok(false) if screen.model.state == State::Error => "error",
        Ok(false) => "cancelled",
        Ok(true) => "done",
    };
    lifecycle(screen, end, outcome).await;
    result
}

fn setup_workers(
    screen: &mut Screen,
    client: &reqwest::Client,
    port: Option<u16>,
) -> Result<Option<orchestration::Parent>, Error> {
    let roles = match extensions::roles(&screen.views.config) {
        Ok(value) => value,
        Err(error) => {
            let message = format!("config.scm: {error}");
            show_text(screen, &message);
            return Ok(None);
        }
    };
    let data = orchestration::parent(
        roles,
        client,
        port,
        &screen.views.handlers,
        &screen.views.instructions,
    )?;
    let settings = Some(data);
    Ok(settings)
}
async fn run_turn(
    terminal: &mut Render<'_>,
    screen: &mut Screen,
    events: &mut Input<'_>,
    work: (Option<&mut Conversation>, &mut session::Execution),
    client: &reqwest::Client,
    port: Option<u16>,
) -> Result<bool, Error> {
    let (request, execution) = work;
    let provider = extensions::active(&screen.views.settings).clone();
    let Some(parent) = setup_workers(screen, client, port)? else {
        return Ok(false);
    };
    let reviewing = request.is_none();
    let begin = ui::Message::Begin(reviewing);
    let mut turn = session::start(&parent, &provider, request, execution);
    ui::update(&mut screen.model, begin);
    let result = begin_turn(terminal, screen, events, &mut turn, execution).await;
    session::close(turn, |delta| {
        let update = session::Event::Update(delta);
        let event = ui::Message::Agent(update);
        ui::update(&mut screen.model, event);
    })
    .await;
    result
}

async fn begin_turn(
    terminal: &mut Render<'_>,
    screen: &mut Screen,
    events: &mut Input<'_>,
    turn: &mut session::Turn<'_>,
    execution: &mut session::Execution,
) -> Result<bool, Error> {
    let event = if screen.model.reviewing {
        "review_start"
    } else {
        "agent_start"
    };
    let file = extensions::file(Extension::Lifecycle);
    let path = screen.views.handlers.with_file_name(file);
    let source = extensions::source(Extension::Lifecycle);
    let args = [event, ""];
    let hook = crate::hooks::invoke(&path, source, "on-event", &args);
    tokio::pin!(hook);
    loop {
        paint(terminal, screen, execution)?;
        let message = tokio::select! {
            result = &mut hook => {
                report_hook(screen, event, "", result);
                break;
            }
            input = events.next() => translate(screen, input.ok_or(Error::Disconnected)??)?,
        };
        let active = Some(&mut *turn);
        if let Outcome::End(completed) = effect(screen, execution, active, message).await? {
            return Ok(completed);
        }
    }
    present(terminal, screen, events, turn, execution).await
}

async fn workflow(
    screen: &mut Screen,
    state: &session::Session,
    action_name: &str,
) -> Option<SessionStep> {
    let pending = (!editor::draft(&screen.model.editor).is_empty()).to_string();
    let facts = screen.model.facts.to_string();
    let empty = state.conversation.history.is_empty().to_string();
    let args = [action_name, &pending, &facts, &empty];
    let file = screen.views.handoff.as_path();
    let path = Some(file);
    let source = extensions::source(Extension::Handoff);
    let result = crate::hooks::policy(path, source, "session-workflow", &args).await;
    let action = match result {
        Ok(Some(value)) => value,
        other => {
            let notice = format!("handoff.scm: {other:?}\n");
            show_text(screen, &notice);
            return None;
        }
    };
    if let Some(notice) = action.strip_prefix("notice ") {
        show_text(screen, notice);
        ui::update(&mut screen.model, ui::Message::Newline);
        return None;
    }
    let Ok(step) = <SessionStep as clap::ValueEnum>::from_str(&action, false) else {
        invalid_action(screen, "handoff.scm", &action);
        return None;
    };
    Some(step)
}

async fn session_action(
    terminal: &mut Render<'_>,
    message: (String, Command, String, String),
    screen: &mut Screen,
    state: &mut session::Session,
) -> Result<Option<String>, Error> {
    let (draft, command, arguments, route) = message;
    if !matches!(
        command,
        Command::New | Command::Sessions | Command::Resume | Command::Workflow
    ) {
        let sent = Some(draft);
        return Ok(sent);
    }
    let action_name = if command == Command::Workflow {
        draft.trim()
    } else {
        route.as_str()
    };
    let Some(step) = workflow(screen, state, action_name).await else {
        return Ok(None);
    };
    let source = extensions::source(Extension::Handoff);
    match step {
        SessionStep::Reset => {
            let fresh = Conversation::default();
            reset(screen, state, fresh).await?;
        }
        SessionStep::List => {
            let notice = match sessions::list(&state.root, &state.project).await {
                Ok(list) => list,
                Err(error) => feedback(&screen.views.handlers, "sessions", &error).await,
            };
            show_text(screen, &notice);
            ui::update(&mut screen.model, ui::Message::Newline);
        }
        SessionStep::Resume => {
            terminal(screen, true)?;
            match sessions::load(&state.root, &state.project, &arguments).await {
                Ok(saved) => {
                    if !reset(screen, state, saved).await? {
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
        SessionStep::Prompt | SessionStep::Fresh | SessionStep::Checkpoint => {
            if !provider_ready(screen).await {
                restore(screen, draft);
                return Ok(None);
            }
            let original = draft;
            let handoff = screen.views.handoff.as_path();
            let prompt_path = Some(handoff);
            let prompt =
                crate::hooks::policy(prompt_path, source, "handoff", &[original.as_str()]).await;
            let prompt = match prompt {
                Ok(Some(value)) if !value.trim().is_empty() => value,
                _ => {
                    let notice = feedback(&screen.views.handlers, "handoff", &"").await;
                    show_text(screen, &notice);
                    return Ok(None);
                }
            };
            if !matches!(step, SessionStep::Prompt) {
                if matches!(step, SessionStep::Checkpoint)
                    && let Err(error) = session::save(state).await
                {
                    let warning = feedback(&screen.views.handlers, "checkpoint", &error).await;
                    show_text(screen, &warning);
                    return Ok(None);
                }
                let fresh = Conversation::default();
                if !reset(screen, state, fresh).await? {
                    return Ok(None);
                }
            }
            let next = Some(prompt);
            return Ok(next);
        }
    }
    Ok(None)
}

async fn reset(
    screen: &mut Screen,
    state: &mut session::Session,
    mut conversation: Conversation,
) -> Result<bool, Error> {
    let snapshot = match load_instructions(screen).await {
        Ok(value) => value,
        Err(error) => {
            let notice = feedback(&screen.views.handlers, "reset", &error).await;
            show_text(screen, &notice);
            return Ok(false);
        }
    };
    conversation.instructions = snapshot;
    session::replace(state, conversation).await?;
    ui::update(&mut screen.model, ui::Message::Reset);
    Ok(true)
}

fn replay_session(
    terminal: &mut Render<'_>,
    screen: &mut Screen,
    conversation: &Conversation,
) -> Result<(), Error> {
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
    let tools = ui::Message::ToolHistory(history);
    ui::update(&mut screen.model, tools);
    Ok(())
}

async fn startup(
    terminal: &mut Render<'_>,
    screen: &mut Screen,
    root: &std::path::Path,
    project: &str,
    continue_session: bool,
) -> Result<Conversation, Error> {
    extensions::initialize(&mut screen.views.config).await?;
    let enabled = extensions::text(&mut screen.views.config, &[]) == "true";
    let spinner = ui::Message::Spinner(enabled);
    ui::update(&mut screen.model, spinner);
    let mut conversation = Conversation::default();
    if continue_session {
        match sessions::resume(root, project).await {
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
    conversation.instructions = load_instructions(screen).await?;
    Ok(conversation)
}

fn route_message<'draft>(screen: &mut Screen, draft: &'draft str) -> (String, &'draft str) {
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
    (route, args)
}

fn locations(
    extensions_dir: Option<std::path::PathBuf>,
    port: Option<u16>,
) -> Result<(std::path::PathBuf, std::path::PathBuf, String), Error> {
    let directory = config::directory()?;
    let root = directory.join("sessions");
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

async fn handle_context(
    screen: &mut Screen,
    state: &mut session::Session,
    command: Command,
    args: &str,
) -> bool {
    let previous = state.conversation.omitted.clone();
    if let Some(notice) = context_command(
        &screen.views.handlers,
        &mut state.conversation,
        command,
        args,
        &screen.model.metrics,
    )
    .await
    {
        show_text(screen, &notice);
        ui::update(&mut screen.model, ui::Message::Newline);
        if previous != state.conversation.omitted
            && let Err(error) = session::save(state).await
        {
            let warning = feedback(&screen.views.handlers, "selection", &error).await;
            show_text(screen, &warning);
        }
        return true;
    }
    false
}

async fn handle_draft(
    screen: &mut Screen,
    state: &mut session::Session,
    draft: String,
    context: DraftContext<'_, '_>,
) -> Result<Option<String>, Error> {
    let Some(draft) = command_alias(screen, draft).await else {
        return Ok(None);
    };
    let (route, args) = route_message(screen, &draft);
    let command: Command = clap::ValueEnum::from_str(&route, false).map_err(io::Error::other)?;
    if matches!(command, Command::Review | Command::Send) && !provider_ready(screen).await {
        restore(screen, draft);
        return Ok(None);
    }
    let DraftContext {
        terminal,
        events,
        client,
        port,
    } = context;
    if instruction_command(screen, &mut state.conversation, command).await
        || handle_context(screen, state, command, args).await
        || local_action(
            (command, &route, args),
            state,
            terminal,
            screen,
            events,
            client,
            port,
        )
        .await?
    {
        return Ok(None);
    }
    let arguments = args.to_owned();
    session_action(terminal, (draft, command, arguments, route), screen, state).await
}

#[tracing::instrument]
pub async fn run(
    port: Option<u16>,
    extensions_dir: Option<std::path::PathBuf>,
    continue_session: bool,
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
        let mut render = |screen: &mut Screen, loading| draw(&mut terminal, screen, loading);
        let task = drive(
            &mut events,
            &mut render,
            port,
            extensions_dir,
            continue_session,
        );
        Box::pin(task).await
    }
    .await;
    let clear = herdr::write(State::Clear);
    let cleanup = crossterm::execute!(
        io::stdout(),
        event::PopKeyboardEnhancementFlags,
        event::DisableMouseCapture,
        event::DisableBracketedPaste
    );
    let restore = ratatui::try_restore();
    let outcome = orchestration::finish(result, clear, Error::Multiple);
    let commands = orchestration::finish(outcome, cleanup, Error::Multiple);
    if let Some(id) = orchestration::finish(commands, restore, Error::Multiple)? {
        use std::io::Write as _;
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
    let layout = view(terminal, &mut screen.views, &screen.model, loading)?;
    ui::update(&mut screen.model, layout);
    Ok(())
}

pub fn translate(screen: &mut Screen, event: event::Event) -> Result<ui::Message<'static>, Error> {
    let message = match event {
        event::Event::Key(key) if key.kind != event::KeyEventKind::Release => {
            return key_message(screen, key);
        }
        event::Event::Paste(text) => ui::Message::Paste(text),
        event::Event::Mouse(mouse) => ui::Message::Mouse(mouse.kind),
        event::Event::FocusGained
        | event::Event::FocusLost
        | event::Event::Key(_)
        | event::Event::Resize(..) => ui::Message::Refresh,
    };
    Ok(message)
}

fn paint(
    terminal: &mut Render<'_>,
    screen: &mut Screen,
    execution: &mut session::Execution,
) -> Result<(), Error> {
    let mode = modal::mode(&screen.model.transcript.tools);
    let activity = session::activity(execution, mode == "compact", mode == "full");
    if let Some(snapshot) = activity.now_or_never() {
        let message = ui::Message::Activity(snapshot);
        ui::update(&mut screen.model, message);
    }
    let state = screen.model.state;
    herdr::publish(&mut screen.views.reporter, state)?;
    terminal(screen, false)
}

async fn effect(
    screen: &mut Screen,
    execution: &mut session::Execution,
    turn: Option<&mut session::Turn<'_>>,
    message: ui::Message<'_>,
) -> Result<Outcome, Error> {
    let outcome = match ui::update(&mut screen.model, message) {
        ui::Effect::None => Outcome::Refresh,
        ui::Effect::End(completed) => Outcome::End(completed),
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
        ui::Effect::Dispatch(action) => dispatch(screen, turn, action).await,
    };
    Ok(outcome)
}

async fn dispatch(
    screen: &mut Screen,
    turn: Option<&mut session::Turn<'_>>,
    action: Action,
) -> Outcome {
    match action {
        Action::Exit if turn.is_none() => return Outcome::Exit,
        Action::Cancel | Action::Exit => {
            if turn.is_some() {
                let notice = extensions::text(&mut screen.views.interface, &["cancelled"]);
                let cancelled = ui::Message::Cancelled(notice);
                ui::update(&mut screen.model, cancelled);
                return Outcome::End(false);
            }
        }
        Action::Submit(message) if turn.is_none() => return Outcome::Submit(message),
        Action::Submit(message) => restore(screen, message),
        Action::Steer(message) => {
            if let Some(active) = turn
                && !screen.model.reviewing
            {
                session::steer(active, message);
            } else {
                restore(screen, message);
                if screen.model.reviewing {
                    let notice = extensions::text(&mut screen.views.interface, &["isolated"]);
                    show_text(screen, &notice);
                }
            }
        }
        Action::Job(notice) => lifecycle(screen, "job_complete", &notice).await,
        Action::Refresh => {}
    }
    Outcome::Refresh
}

pub async fn present(
    terminal: &mut Render<'_>,
    screen: &mut Screen,
    events: &mut Input<'_>,
    turn: &mut session::Turn<'_>,
    execution: &mut session::Execution,
) -> Result<bool, Error> {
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
        let active = Some(&mut *turn);
        if let Outcome::End(completed) = effect(screen, execution, active, message).await? {
            return Ok(completed);
        }
        if updated {
            session::drain_ready(turn, |delta| {
                let update = session::Event::Update(delta);
                let delta_message = ui::Message::Agent(update);
                ui::update(&mut screen.model, delta_message);
            });
        }
    }
}

async fn next_message(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    state: &mut session::Session,
) -> Result<Option<Submission>, Error> {
    reload_provider(screen).await;
    loop {
        if session::capture(state).await? && provider_ready(screen).await {
            let notice = Some(Submission::WorkerNotice);
            return Ok(notice);
        }
        let execution = &mut state.execution;
        paint(terminal, screen, execution)?;
        let message = if let Some(deadline) = screen.model.exit_until {
            tokio::select! {
                biased;
                () = tokio::time::sleep_until(deadline) => ui::Message::ExitExpired,
                result = input(events, screen, execution, None) => result?,
            }
        } else {
            input(events, screen, execution, None).await?
        };
        match effect(screen, execution, None, message).await? {
            Outcome::Refresh | Outcome::End(_) => {}
            Outcome::Exit => return Ok(None),
            Outcome::Submit(message) => {
                let draft = Submission::Draft(message);
                let next = Some(draft);
                return Ok(next);
            }
        }
    }
}

pub async fn drive(
    events: &mut Input<'_>,
    terminal: &mut Render<'_>,
    port: Option<u16>,
    extensions_dir: Option<std::path::PathBuf>,
    continue_session: bool,
) -> Result<Option<String>, Error> {
    let (root, extensions, project) = locations(extensions_dir, port)?;

    let mut screen = new_screen(&extensions).await?;
    draw_initial(continue_session, terminal, &mut screen)?;
    let policy = reqwest::redirect::Policy::none();
    let client = reqwest::Client::builder().redirect(policy).build()?;
    let conversation = startup(terminal, &mut screen, &root, &project, continue_session).await?;
    let mut state = session::new(root, project, conversation)?;
    let result = async {
        loop {
            session::activate(&mut state).await?;
            let Some(submission) = next_message(terminal, events, &mut screen, &mut state).await?
            else {
                break;
            };
            let draft = match submission {
                Submission::WorkerNotice => None,
                Submission::Draft(draft) => {
                    let context = DraftContext {
                        terminal,
                        events,
                        client: &client,
                        port,
                    };
                    let Some(message) =
                        handle_draft(&mut screen, &mut state, draft, context).await?
                    else {
                        continue;
                    };
                    let user = ui::Message::User(&message);
                    ui::update(&mut screen.model, user);
                    Some(message)
                }
            };
            let (result, saved) = session::exchange(
                &mut state,
                draft,
                async |session| {
                    reply(terminal, &mut screen, events, session, false, &client, port).await
                },
                |completed| *completed,
            )
            .await;
            if let Err(error) = saved {
                let notice = feedback(&screen.views.handlers, "save", &error).await;
                show_text(&mut screen, &notice);
            }
            result?;
        }
        Ok(())
    }
    .await;
    let cleanup = session::shutdown(&mut state).await;
    orchestration::finish(result, cleanup, Error::Multiple)?;
    Ok(state.conversation.saved_id)
}
