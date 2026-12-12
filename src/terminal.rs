use crate::capabilities::layout;
use crate::modal;
use crate::workers;
use crate::{
    editor::{self, Action, Binding, Editor},
    extensions::{self, Extension, Renderer, Settings},
    footer,
    herdr::{self, Reporter, State},
    theme,
    transcript::{self, Transcript},
};
use crossterm::event;
use futures_util::StreamExt as _;
use pank::{
    chat, config,
    context::{self, Conversation},
    instructions, jobs, sessions,
};
use ratatui::style::Stylize as _;
use std::{io, time::Duration};
use tokio::sync::mpsc;

#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum Destination {
    Chat,
    Tools,
}

#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum Command {
    Cache,
    Context,
    Continue,
    Handoff,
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
    Spawn,
    StopJob,
    Usage,
    Worker,
    WorkerSteer,
    Workers,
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
    #[error(transparent)]
    Sessions(#[from] sessions::Error),
    #[error(transparent)]
    Size(#[from] std::num::TryFromIntError),
    #[error(transparent)]
    Theme(#[from] theme::Error),
    #[error(transparent)]
    Time(#[from] std::time::SystemTimeError),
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

struct Screen {
    activity: Renderer,
    agents: usize,
    bindings: Renderer,
    builtins: Renderer,
    commands: std::path::PathBuf,
    config: Renderer,
    editor: Editor,
    exit_until: Option<tokio::time::Instant>,
    footer: footer::Footer,
    handlers: std::path::PathBuf,
    handoff: std::path::PathBuf,
    instructions: std::path::PathBuf,
    interface: Renderer,
    jobs: jobs::Registry,
    layout: Renderer,
    native_mouse: bool,
    processes: usize,
    prompt: Renderer,
    reporter: Reporter,
    responses: Renderer,
    settings: Settings,
    spinner: usize,
    spinner_enabled: bool,
    state: State,
    status: Renderer,
    stop_until: Option<tokio::time::Instant>,
    theme: Renderer,
    tool_view: Renderer,
    transcript: Transcript,
    workers: workers::Pool,
}

fn new_screen(extensions: &std::path::Path, jobs: jobs::Registry) -> io::Result<Screen> {
    let cwd = std::env::current_dir()?;
    let path = |extension| {
        let name = extensions::file(extension);
        extensions.join(name)
    };
    Ok(Screen {
        agents: 0,
        workers: workers::Pool::default(),
        native_mouse: false,
        processes: 0,
        activity: extensions::renderer(extensions, Extension::Activity)?,
        bindings: extensions::renderer(extensions, Extension::Keybindings)?,
        instructions: path(Extension::Instructions),
        interface: extensions::renderer(extensions, Extension::Interface)?,
        handlers: path(Extension::Tools),
        handoff: path(Extension::Handoff),
        builtins: extensions::renderer(extensions, Extension::Builtins)?,
        commands: path(Extension::Commands),
        config: extensions::renderer(extensions, Extension::Config)?,
        stop_until: None,
        exit_until: None,
        spinner_enabled: false,
        jobs,
        layout: extensions::renderer(extensions, Extension::Layout)?,
        prompt: extensions::renderer(extensions, Extension::Prompt)?,
        tool_view: extensions::renderer(extensions, Extension::ToolView)?,
        transcript: Transcript::default(),
        editor: Editor::default(),
        spinner: 0,
        footer: footer::new(&cwd),
        settings: extensions::settings(extensions)?,
        reporter: Reporter::default(),
        responses: extensions::renderer(extensions, Extension::Responses)?,
        state: State::Idle,
        status: extensions::renderer(extensions, Extension::Status)?,
        theme: extensions::renderer(extensions, Extension::Theme)?,
    })
}

fn phase(screen: &Screen) -> &'static str {
    if screen.state == State::Working {
        "streaming"
    } else {
        "idle"
    }
}

async fn reload_provider(screen: &mut Screen) {
    if extensions::refresh(&mut screen.settings).await {
        screen.footer.metrics = chat::Metrics::default();
    }
}

fn activity(screen: &mut Screen) -> Vec<ratatui::text::Line<'static>> {
    let frame = if screen.spinner_enabled {
        screen.spinner.to_string()
    } else {
        String::new()
    };
    let count = screen.processes.to_string();
    let agents = (screen.agents + workers::running(&screen.workers)).to_string();
    let args = [phase(screen), &frame, &count, &agents];
    let rows = extensions::text(&mut screen.activity, &args);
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
    let (home, codex) = config::instruction_roots()?;
    let cwd = std::env::current_dir()?;
    let snapshot = instructions::discover(&home, &codex, &cwd, &screen.instructions).await?;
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
    match pank::hooks::policy(path, source, "feedback", &args).await {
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
                feedback(&screen.handlers, "reloaded", &report).await
            }
            Err(error) => feedback(&screen.handlers, "reload", &error).await,
        },
        Command::Cache
        | Command::Continue
        | Command::Context
        | Command::Handoff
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
        | Command::Spawn
        | Command::StopJob
        | Command::Usage
        | Command::Worker
        | Command::WorkerSteer
        | Command::Workers => return false,
    };
    transcript::text(&mut screen.transcript, &notice);
    transcript::newline(&mut screen.transcript);
    true
}

async fn command_alias(screen: &mut Screen, draft: String) -> Option<String> {
    let command = draft.trim();
    if !command.starts_with('/') || command.contains('\n') {
        return Some(draft);
    }
    let source = extensions::source(Extension::Commands);
    let args = [command];
    let result = pank::hooks::invoke(&screen.commands, source, "handle-command", &args).await;
    let notice = match result {
        Ok(None) => return Some(draft),
        Ok(Some(value)) if value.starts_with('/') => return Some(value),
        Ok(Some(value)) => value,
        Err(reason) => format!("commands.scm: {reason}"),
    };
    transcript::text(&mut screen.transcript, &notice);
    transcript::newline(&mut screen.transcript);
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
        Command::Continue
        | Command::Handoff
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
        | Command::Spawn
        | Command::StopJob
        | Command::Worker
        | Command::WorkerSteer
        | Command::Workers => return None,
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

fn status_line(screen: &mut Screen) -> String {
    let state = phase(screen);
    let provider = extensions::active(&screen.settings);
    let args = footer::args(&screen.footer, state, provider);
    let values = args.iter().map(String::as_str).collect::<Vec<_>>();
    let mut line = extensions::text(&mut screen.status, &values);
    for (renderer, label) in [
        (&screen.activity, "Activity error | "),
        (&screen.builtins, "Builtins error | "),
        (&screen.bindings, "Keybindings error | "),
        (&screen.layout, "Layout error | "),
        (&screen.config, "Config error | "),
        (&screen.responses, "Responses error | "),
        (&screen.theme, "Theme error | "),
        (&screen.tool_view, "Tool view error | "),
        (&screen.status, "Status error \u{b7} "),
        (&screen.prompt, "Prompt error \u{b7} "),
    ] {
        if extensions::failed(renderer) {
            line.insert_str(0, label);
        }
    }
    if screen.stop_until.is_some() && screen.processes > 0 {
        let hint = extensions::text(&mut screen.interface, &["interrupt"]);
        line.insert_str(0, &hint);
    }
    if screen.native_mouse {
        let hint = extensions::text(&mut screen.interface, &["selection"]);
        line.insert_str(0, &hint);
    }
    if screen.exit_until.is_some() {
        let hint = extensions::text(&mut screen.interface, &["exit"]);
        line.insert_str(0, &hint);
    }
    if let Some(reason) = extensions::error(&screen.settings) {
        line.insert_str(0, &format!("Provider error: {reason} | "));
    }
    line
}

fn draw(
    terminal: &mut ratatui::DefaultTerminal,
    screen: &mut Screen,
    loading: bool,
) -> Result<(), Error> {
    let area = terminal.size()?;
    let rendered = extensions::text(&mut screen.prompt, &[editor::draft(&screen.editor)]);
    let settings = extensions::text(&mut screen.layout, &[]);
    let spacing = theme::spacing(&settings)?;
    let boxed = area.height >= 4 && area.width >= 4;
    let border = if boxed { 2 } else { 0 };
    let available = area.width.saturating_sub(border);
    let maximum = available.saturating_sub(1).midpoint(0);
    let padding = if boxed { spacing.input.min(maximum) } else { 0 };
    let width = usize::from(available - padding * 2);
    let (content, caret, column) = editor::layout(&screen.editor, &rendered, width);
    let rows = content.split('\n').count().max(caret + 1);
    let total = u16::try_from(rows)?;
    let cursor_x = u16::try_from(column)? + u16::from(boxed) + padding;
    let limit = area.height.midpoint(0).max(border + 1);
    let height = total.saturating_add(border).min(limit);
    let editor_offset = u16::try_from(caret + 1)?.saturating_sub(height - border);
    let cursor_y = u16::try_from(caret)? - editor_offset + u16::from(boxed);
    let palette = extensions::text(&mut screen.theme, &[]);
    let colors = theme::parse(&palette)?;
    let frame_border = if boxed {
        let style = extensions::text(&mut screen.interface, &["border"]);
        let kind = style.parse().map_err(io::Error::other)?;
        Some((padding, kind))
    } else {
        None
    };
    let prompt = layout::prompt(content, editor_offset, frame_border, &colors);
    let activity = activity(screen);
    let count = activity.len();
    let activity_height = u16::try_from(count)?;
    let remaining = area.height.saturating_sub(height + 1 + activity_height);
    let gap = remaining.min(spacing.activity);
    let line = status_line(screen);
    let footer = footer::styled(&line);
    let lines = footer.height();
    let available_rows = remaining.saturating_sub(gap);
    let footer_height = u16::try_from(lines)?.min(available_rows);
    let order = extensions::text(&mut screen.interface, &["rows"]);
    let rect = ratatui::layout::Rect::new(0, 0, area.width, area.height);
    let [body, _gap, above, editor, bar] =
        layout::regions(rect, &order, [gap, activity_height, height, footer_height])?;
    terminal.draw(|frame| {
        if loading {
            let notice = extensions::text(&mut screen.interface, &["loading"]);
            let loading_line = ratatui::text::Line::from(notice).fg(colors.accent);
            layout::paragraph(frame, body, loading_line);
        } else {
            crate::capabilities::layout::render(
                frame,
                body,
                &mut screen.transcript,
                &colors,
                &mut screen.responses,
                &spacing,
            );
        }
        layout::paragraph(frame, above, activity);
        layout::paint(frame, editor, prompt);
        if cursor_x < editor.width
            && cursor_y < editor.height
            && !modal::open(&screen.transcript.tools)
        {
            let position = (editor.x + cursor_x, editor.y + cursor_y);
            frame.set_cursor_position(position);
        }
        layout::paragraph(frame, bar, footer);
        if !loading {
            modal::render(
                frame,
                &mut screen.transcript.tools,
                &colors,
                &mut screen.tool_view,
            );
        }
    })?;
    Ok(())
}

async fn input(events: &mut event::EventStream, screen: &mut Screen) -> Result<Action, Error> {
    let prompt_args = [editor::draft(&screen.editor)];
    let state = phase(screen);
    let provider = extensions::active(&screen.settings);
    let args = footer::args(&screen.footer, state, provider);
    let status_args = args.iter().map(String::as_str).collect::<Vec<_>>();
    let deadline = screen.stop_until;
    let next = tokio::select! {
        result = workers::advance(&mut screen.workers), if workers::running(&screen.workers) > 0 => {
            result.map_err(io::Error::other)?;
            workers::deliver(&mut screen.workers,&mut screen.transcript);
            return Ok(Action::Refresh);
        },
        () = async { if let Some(time) = deadline {tokio::time::sleep_until(time).await;} }, if deadline.is_some() => {
            screen.stop_until = None;
            return Ok(Action::Refresh);
        },
        notice = jobs::next_notice(&screen.jobs) => return Ok(Action::Job(notice)),
        _tick = screen.footer.refresh.tick() => {
            footer::update(&mut screen.footer).await;
            if screen.state != State::Working {
                reload_provider(screen).await;
            }
            return Ok(Action::Refresh);
        },
        () = extensions::changed(&mut screen.config,&[]) => {
            screen.spinner_enabled = extensions::text(&mut screen.config,&[]) == "true";
            return Ok(Action::Refresh);
        },
        () = extensions::changed(&mut screen.activity,&["streaming","0","1","1"]) => return Ok(Action::Refresh),
        () = extensions::changed(&mut screen.builtins,&["probe", ""]) => return Ok(Action::Refresh),
        () = extensions::changed(&mut screen.bindings,&["Enter","false","false","false","chat","idle","sample","false","false"]) => return Ok(Action::Refresh),
        () = extensions::changed(&mut screen.interface,&["loading"]) => return Ok(Action::Refresh),
        () = extensions::changed(&mut screen.layout,&[]) => return Ok(Action::Refresh),
        () = extensions::changed(&mut screen.responses,&["sample", "80"]) => return Ok(Action::Refresh),
        () = extensions::changed(&mut screen.tool_view,&["compact"]) => return Ok(Action::Refresh),
        () = extensions::changed(&mut screen.theme,&[]) => return Ok(Action::Refresh),
        () = extensions::changed(&mut screen.status,&status_args) => return Ok(Action::Refresh),
        () = extensions::changed(&mut screen.prompt,&prompt_args) => return Ok(Action::Refresh),
        event = events.next() => event,
    };
    let event = next.ok_or(Error::Disconnected)??;
    apply_input(screen, event).await
}

async fn apply_input(screen: &mut Screen, event: event::Event) -> Result<Action, Error> {
    let key = match event {
        event::Event::Key(key) if key.kind != event::KeyEventKind::Release => key,
        event::Event::Paste(value) => {
            screen.exit_until = None;
            let lines = value.replace("\r\n", "\n").replace('\r', "\n");
            editor::insert(&mut screen.editor, &lines);
            return Ok(Action::Refresh);
        }
        event::Event::Mouse(mouse) => {
            let kind = Some(mouse.kind);
            if modal::open(&screen.transcript.tools) {
                modal::wheel(&mut screen.transcript.tools, mouse.kind);
            } else {
                transcript::scroll(&mut screen.transcript, Binding::Ignore, kind);
            }
            return Ok(Action::Refresh);
        }
        event::Event::FocusGained
        | event::Event::FocusLost
        | event::Event::Key(_)
        | event::Event::Resize(..) => return Ok(Action::Refresh),
    };
    apply_key(screen, key).await
}

async fn apply_key(screen: &mut Screen, key: event::KeyEvent) -> Result<Action, Error> {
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
    let mode = modal::mode(&screen.transcript.tools);
    let draft = editor::draft(&screen.editor).trim();
    let character = matches!(key.code, event::KeyCode::Char(_)).to_string();
    let now = tokio::time::Instant::now();
    let armed = if screen.stop_until.is_some_and(|time| now < time) {
        "jobs"
    } else if screen.exit_until.is_some_and(|time| now < time) {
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
        if screen.agents > 0 {
            "review"
        } else {
            phase(screen)
        },
        draft,
        &character,
        armed,
    ];
    let request = extensions::text(&mut screen.bindings, &args);
    let action = editor::binding(&request).map_err(io::Error::other)?;
    if matches!(
        action,
        Binding::Cancel
            | Binding::Interrupt
            | Binding::StopJobs
            | Binding::ConfirmExit
            | Binding::Exit
    ) && key.kind != event::KeyEventKind::Press
    {
        return Ok(Action::Refresh);
    }
    screen.exit_until = None;
    screen.stop_until = None;
    if matches!(action, Binding::StopJobs) {
        jobs::stop_all(&screen.jobs).await;
        return Ok(Action::Refresh);
    }
    if matches!(action, Binding::Interrupt) {
        if jobs::running(&screen.jobs).await > 0 {
            screen.stop_until = Some(now + Duration::from_secs(1));
        }
        return Ok(Action::Cancel);
    }
    if matches!(action, Binding::ConfirmExit) {
        let window = Duration::from_secs(2);
        screen.exit_until = Some(tokio::time::Instant::now() + window);
        return Ok(Action::Refresh);
    }
    if matches!(action, Binding::Exit) {
        return Ok(Action::Exit);
    }
    if matches!(action, Binding::Cancel) {
        return Ok(Action::Cancel);
    }
    if matches!(action, Binding::ToggleMouse) {
        toggle_mouse(screen)?;
        return Ok(Action::Refresh);
    }
    if matches!(action, Binding::WorkerSteer) {
        steer_worker(screen).await;
        return Ok(Action::Refresh);
    }
    if matches!(action, Binding::Steer) {
        let message = editor::take(&mut screen.editor);
        let steer = Action::Steer(message);
        return Ok(steer);
    }
    if modal::handle(&mut screen.transcript.tools, action) {
        if request.starts_with("consume:") {
            editor::take(&mut screen.editor);
        }
        return Ok(Action::Refresh);
    }
    if transcript::scroll(&mut screen.transcript, action, None) {
        return Ok(Action::Refresh);
    }
    let result = editor::handle(&mut screen.editor, action, &name);
    Ok(result)
}

fn toggle_mouse(screen: &mut Screen) -> io::Result<()> {
    if screen.native_mouse {
        crossterm::execute!(io::stdout(), event::EnableMouseCapture)?;
    } else {
        crossterm::execute!(io::stdout(), event::DisableMouseCapture)?;
    }
    screen.native_mouse = !screen.native_mouse;
    Ok(())
}

fn invalid_action(screen: &mut Screen, file: &str, action: &str) {
    let notice = format!("{file}: invalid action {action}\n");
    transcript::text(&mut screen.transcript, &notice);
}

async fn worker_policy(screen: &mut Screen, original: &str, args: &str) -> Option<String> {
    let file = screen.handlers.with_file_name("agent.scm");
    let file = file.as_path();
    let path = Some(file);
    let running = workers::running(&screen.workers).to_string();
    let values = [original, args, &running];
    let policy = pank::hooks::policy(path, pank::runtime::AGENT, "worker-workflow", &values).await;
    let action = match policy {
        Ok(Some(value)) => value,
        other => {
            let notice = format!("agent.scm: {other:?}\n");
            transcript::text(&mut screen.transcript, &notice);
            return None;
        }
    };
    if let Some(notice) = action.strip_prefix("notice ") {
        transcript::text(&mut screen.transcript, notice);
        transcript::newline(&mut screen.transcript);
        return None;
    }

    Some(action)
}

async fn steer_worker(screen: &mut Screen) {
    let message = editor::take(&mut screen.editor);
    if let Some((_, text)) = message.trim().split_once(char::is_whitespace) {
        let args = text.trim();
        let Some(route) = worker_policy(screen, "worker-steer", args).await else {
            return;
        };
        if !matches!(
            clap::ValueEnum::from_str(&route, false),
            Ok(Command::WorkerSteer)
        ) {
            invalid_action(screen, "agent.scm", &route);
            return;
        }
        let notice = match workers::command(&screen.workers, &route, args) {
            Ok(value) => value,
            Err(error) => match error {
                workers::Error::Usage => {
                    let usage = extensions::text(&mut screen.interface, &["worker"]);
                    format!("{error}: {usage}")
                }
                workers::Error::Closed(..)
                | workers::Error::Invalid(_)
                | workers::Error::Missing(_) => error.to_string(),
            },
        };
        let line = format!("\n{notice}\n");
        transcript::text(&mut screen.transcript, &line);
    }
}

async fn worker_action(
    screen: &mut Screen,
    route: &str,
    action: Command,
    args: &str,
    client: &reqwest::Client,
    port: Option<u16>,
) -> Result<(), Error> {
    let notice = match action {
        Command::Spawn if args.is_empty() => extensions::text(&mut screen.interface, &["spawn"]),
        Command::Spawn => {
            let launch = workers::Launch {
                client: client.clone(),
                handlers: screen.handlers.clone(),
                instructions: load_instructions(screen).await?,
                limit: extensions::request_limit(&screen.config)?,
                port,
                provider: extensions::active(&screen.settings).clone(),
            };
            workers::start(&mut screen.workers, launch, args)
        }
        Command::Cache
        | Command::Continue
        | Command::Context
        | Command::Handoff
        | Command::Instructions
        | Command::Job
        | Command::Jobs
        | Command::New
        | Command::Omit
        | Command::Preview
        | Command::Reload
        | Command::Restore
        | Command::Resume
        | Command::Review
        | Command::Send
        | Command::Sessions
        | Command::StopJob
        | Command::Usage
        | Command::Worker
        | Command::WorkerSteer
        | Command::Workers => match workers::command(&screen.workers, route, args) {
            Ok(value) => value,
            Err(error) => error.to_string(),
        },
    };
    transcript::text(&mut screen.transcript, &notice);
    transcript::newline(&mut screen.transcript);
    Ok(())
}

async fn local_action(
    request: (Command, &str, &str),
    terminal: &mut ratatui::DefaultTerminal,
    screen: &mut Screen,
    events: &mut event::EventStream,
    client: &reqwest::Client,
    port: Option<u16>,
) -> Result<bool, Error> {
    let (command, route, arguments) = request;
    match command {
        Command::Preview => {
            let state = arguments;
            let directory = screen.handlers.parent();
            let card = chat::preview(directory, state).await;
            transcript::text(&mut screen.transcript, &card);
            transcript::newline(&mut screen.transcript);
        }
        Command::Jobs | Command::Job | Command::StopJob => {
            let path = screen.handlers.with_file_name("agent.scm");
            let file = Some(&*path);
            let message = jobs::dispatch(&screen.jobs, file, route, arguments).await;
            transcript::text(&mut screen.transcript, &message);
            transcript::newline(&mut screen.transcript);
        }
        Command::Review => {
            let heading = extensions::text(&mut screen.interface, &["review"]);
            transcript::text(&mut screen.transcript, &heading);
            reply(terminal, screen, events, None, client, port).await?;
        }
        Command::Cache
        | Command::Continue
        | Command::Context
        | Command::Handoff
        | Command::Instructions
        | Command::New
        | Command::Omit
        | Command::Reload
        | Command::Restore
        | Command::Resume
        | Command::Send
        | Command::Sessions
        | Command::Spawn
        | Command::Usage
        | Command::Worker
        | Command::WorkerSteer
        | Command::Workers => return Ok(false),
    }
    Ok(true)
}

async fn next_message(
    terminal: &mut ratatui::DefaultTerminal,
    events: &mut event::EventStream,
    screen: &mut Screen,
) -> Result<Option<String>, Error> {
    reload_provider(screen).await;
    loop {
        screen.processes = jobs::running(&screen.jobs).await;
        modal::refresh(&mut screen.transcript.tools, &screen.jobs).await;
        let state = screen.state;
        herdr::publish(&mut screen.reporter, state)?;
        draw(terminal, screen, false)?;
        let action = if let Some(deadline) = screen.exit_until {
            tokio::select! {
                biased;
                () = tokio::time::sleep_until(deadline) => {screen.exit_until = None; continue;},
                result = input(events, screen) => result?,
            }
        } else {
            input(events, screen).await?
        };
        match action {
            Action::Steer(message) => editor::restore(&mut screen.editor, message),
            Action::Exit => return Ok(None),
            Action::Cancel | Action::Refresh => {}
            Action::Job(notice) => lifecycle(screen, "job_complete", &notice).await,
            Action::Submit(message) => {
                reload_provider(screen).await;
                if extensions::error(&screen.settings).is_some() {
                    editor::restore(&mut screen.editor, message);
                    continue;
                }
                {
                    let next = Some(message);
                    return Ok(next);
                };
            }
        }
    }
}

async fn lifecycle(screen: &mut Screen, event: &str, detail: &str) {
    let extension = Extension::Lifecycle;
    let file = extensions::file(extension);
    let path = screen.handlers.with_file_name(file);
    let source = extensions::source(extension);
    let args = [event, detail];
    let destination = extensions::text(&mut screen.interface, &[event]);
    let target: Destination = match clap::ValueEnum::from_str(&destination, false) {
        Ok(target) => target,
        Err(reason) => {
            transcript::text(&mut screen.transcript, &reason);
            return;
        }
    };
    let line = match pank::hooks::invoke(&path, source, "on-event", &args).await {
        Ok(None) => return,
        Ok(Some(text)) if matches!(target, Destination::Tools) => {
            return modal::notice(&mut screen.transcript.tools, text);
        }
        Ok(Some(text)) => format!("\n{text}\n"),
        Err(error) => format!("\n{file}: {error} ({event}: {detail})\n"),
    };
    transcript::text(&mut screen.transcript, &line);
}

async fn reply(
    terminal: &mut ratatui::DefaultTerminal,
    screen: &mut Screen,
    events: &mut event::EventStream,
    request: Option<&mut Conversation>,
    client: &reqwest::Client,
    port: Option<u16>,
) -> Result<bool, Error> {
    let reviewing = request.is_none();
    let (start, end) = if reviewing {
        ("review_start", "review_end")
    } else {
        ("agent_start", "agent_end")
    };
    lifecycle(screen, start, "").await;
    screen.agents = usize::from(reviewing);
    let result = run_turn(terminal, screen, events, request, client, port).await;
    screen.agents = 0;
    let outcome = match &result {
        Err(error) => {
            tracing::error!(%error);
            "error"
        }
        Ok(false) if screen.state == State::Error => "error",
        Ok(false) => "cancelled",
        Ok(true) if !reviewing && screen.footer.metrics.paused => "paused",
        Ok(true) => "done",
    };
    lifecycle(screen, end, outcome).await;
    result
}

async fn run_turn(
    terminal: &mut ratatui::DefaultTerminal,
    screen: &mut Screen,
    events: &mut event::EventStream,
    request: Option<&mut Conversation>,
    client: &reqwest::Client,
    port: Option<u16>,
) -> Result<bool, Error> {
    let (sender, mut receiver) = mpsc::channel(32);
    let (steer_tx, steering) = mpsc::unbounded_channel();
    let reviewing = request.is_none();
    let limit = crate::extensions::request_limit(&screen.config)?;
    let initial = chat::Metrics::default();
    let (progress, mut updates) = tokio::sync::watch::channel(initial);
    let provider = extensions::active(&screen.settings).clone();
    let path = screen.handlers.clone();
    let registry = std::sync::Arc::clone(&screen.jobs);
    let mut pending = std::pin::pin!(async {
        if let Some(history) = request {
            let handlers = Some(path.as_path());
            let turn = chat::Turn {
                handlers,
                limit,
                progress: Some(progress),
                registry: &registry,
                steering,
            };
            chat::send_with_handlers(client, port, &provider, history, &sender, turn)
                .await
                .map(Some)
        } else {
            chat::review(client, port, &provider, &sender, path.parent())
                .await
                .map(|()| None)
        }
    });

    let period = Duration::from_millis(100);
    let mut animation = tokio::time::interval(period);
    animation.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    screen.state = State::Working;
    herdr::publish(&mut screen.reporter, State::Working)?;
    loop {
        screen.processes = jobs::running(&screen.jobs).await;
        modal::refresh(&mut screen.transcript.tools, &screen.jobs).await;
        draw(terminal, screen, false)?;
        tokio::select! {
            _tick = animation.tick(), if screen.spinner_enabled => screen.spinner = screen.spinner.wrapping_add(1),
            action = input(events, screen) => match action? {
                Action::Cancel | Action::Exit => {
                    screen.state = State::Idle;
                    modal::finish(&mut screen.transcript.tools,"Cancelled".to_owned());
                    let notice=extensions::text(&mut screen.interface,&["cancelled"]);transcript::text(&mut screen.transcript,&notice);
                    return Ok(false);
                }
                Action::Steer(message) => {
                    if reviewing {
                        editor::restore(&mut screen.editor, message);
                        let notice=extensions::text(&mut screen.interface,&["isolated"]);transcript::text(&mut screen.transcript,&notice);
                    } else {
                        let delivery = steer_tx.send(message);
                        if let Err(error) = delivery {
                                                    editor::restore(&mut screen.editor, error.0);
                        }
                    }
                }
                Action::Job(notice) => lifecycle(screen,"job_complete",&notice).await,
                Action::Submit(message) => editor::restore(&mut screen.editor,message),
                Action::Refresh => {}
            },
            Ok(()) = updates.changed(), if !reviewing => screen.footer.metrics.clone_from(&updates.borrow_and_update()),
            Some(delta)=receiver.recv()=>transcript::append(&mut screen.transcript,delta),
            result=&mut pending=>{
                receiver.close();
                while let Some(delta)=receiver.recv().await {
                    transcript::append(&mut screen.transcript,delta);
                }
                match result {
                    Ok(Some(metrics)) => {
                        if metrics.paused {
                            let notice = feedback(&screen.handlers,"paused",&limit).await;
                            transcript::text(&mut screen.transcript,&notice);
                        }
                        screen.footer.metrics = metrics;
                    }
                    Ok(None) => {},
                    Err(error) => {
                        screen.state = State::Error;
                        let notice = format!(" [error: {error}]");
                        transcript::text(&mut screen.transcript,&notice);
                        return Ok(false);
                    }
                }
                screen.state = State::Done;
                return Ok(true);
            }
        }
    }
}

fn session_id() -> Result<String, Error> {
    let now = std::time::SystemTime::now();
    let elapsed = now.duration_since(std::time::UNIX_EPOCH)?;
    let id = elapsed.as_nanos().to_string();
    Ok(id)
}

async fn session_action(
    terminal: &mut ratatui::DefaultTerminal,
    message: (String, Command, String, String),
    screen: &mut Screen,
    conversation: &mut Conversation,
    id: &mut String,
    root: &std::path::Path,
    project: &str,
) -> Result<Option<String>, Error> {
    let (draft, command, arguments, route) = message;
    if !matches!(
        command,
        Command::New | Command::Sessions | Command::Resume | Command::Continue | Command::Handoff
    ) {
        let sent = Some(draft);
        return Ok(sent);
    }
    let pending = (!editor::draft(&screen.editor).is_empty()).to_string();
    let plan = valid_plan().await.to_string();
    let empty = conversation.history.is_empty().to_string();
    let args = [route.as_str(), &pending, &plan, &empty];
    let file = screen.handoff.as_path();
    let path = Some(file);
    let source = extensions::source(Extension::Handoff);
    let result = pank::hooks::policy(path, source, "session-workflow", &args).await;
    let action = match result {
        Ok(Some(value)) => value,
        other => {
            let notice = format!("handoff.scm: {other:?}\n");
            transcript::text(&mut screen.transcript, &notice);
            return Ok(None);
        }
    };
    if let Some(notice) = action.strip_prefix("notice ") {
        transcript::text(&mut screen.transcript, notice);
        transcript::newline(&mut screen.transcript);
        return Ok(None);
    }
    let Ok(step) = <SessionStep as clap::ValueEnum>::from_str(&action, false) else {
        invalid_action(screen, "handoff.scm", &action);
        return Ok(None);
    };
    match step {
        SessionStep::Reset => {
            reset(screen, conversation, id).await?;
        }
        SessionStep::List => {
            let notice = match sessions::list(root, project).await {
                Ok(list) => list,
                Err(error) => feedback(&screen.handlers, "sessions", &error).await,
            };
            transcript::text(&mut screen.transcript, &notice);
            transcript::newline(&mut screen.transcript);
        }
        SessionStep::Resume => {
            draw(terminal, screen, true)?;
            match sessions::load(root, project, &arguments).await {
                Ok(mut saved) => {
                    if !reset(screen, conversation, id).await? {
                        return Ok(None);
                    }
                    saved.instructions = std::mem::take(&mut conversation.instructions);
                    *conversation = saved;
                    replay_session(terminal, screen, conversation)?;
                }
                Err(error) => {
                    let notice = feedback(&screen.handlers, "resume", &error).await;
                    transcript::text(&mut screen.transcript, &notice);
                }
            }
        }
        SessionStep::Prompt | SessionStep::Fresh | SessionStep::Checkpoint => {
            let original = draft;
            let prompt = pank::hooks::policy(path, source, "handoff", &[original.as_str()]).await;
            let prompt = match prompt {
                Ok(Some(value)) if !value.trim().is_empty() => value,
                _ => {
                    let notice = feedback(&screen.handlers, "handoff", &"").await;
                    transcript::text(&mut screen.transcript, &notice);
                    return Ok(None);
                }
            };
            if !matches!(step, SessionStep::Prompt) {
                if matches!(step, SessionStep::Checkpoint)
                    && let Err(error) = sessions::save(root, project, id, conversation).await
                {
                    let warning = feedback(&screen.handlers, "checkpoint", &error).await;
                    transcript::text(&mut screen.transcript, &warning);
                    return Ok(None);
                }
                if !reset(screen, conversation, id).await? {
                    return Ok(None);
                }
            }
            {
                let next = Some(prompt);
                return Ok(next);
            };
        }
    }
    Ok(None)
}

async fn valid_plan() -> bool {
    let Ok(meta) = tokio::fs::metadata("PLAN.md").await else {
        return false;
    };
    meta.is_file()
        && meta.len() <= 0x0001_0000
        && tokio::fs::read_to_string("PLAN.md")
            .await
            .is_ok_and(|plan| !plan.trim().is_empty())
}

async fn reset(
    screen: &mut Screen,
    conversation: &mut Conversation,
    id: &mut String,
) -> Result<bool, Error> {
    let snapshot = match load_instructions(screen).await {
        Ok(value) => value,
        Err(error) => {
            let notice = feedback(&screen.handlers, "reset", &error).await;
            transcript::text(&mut screen.transcript, &notice);
            return Ok(false);
        }
    };
    *id = session_id()?;
    *conversation = Conversation {
        instructions: snapshot,
        ..Conversation::default()
    };
    screen.state = State::Idle;
    screen.footer.metrics = chat::Metrics::default();
    screen.transcript = Transcript::default();
    Ok(true)
}

fn replay_session(
    terminal: &mut ratatui::DefaultTerminal,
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
    screen.transcript.rows = transcript::replay(recent);
    draw(terminal, screen, false)?;
    if !older.is_empty() {
        let mut rows = transcript::replay(older);
        rows.append(&mut screen.transcript.rows);
        screen.transcript.rows = rows;
        draw(terminal, screen, false)?;
    }
    modal::replay(&mut screen.transcript.tools, history);
    Ok(())
}

async fn startup(
    terminal: &mut ratatui::DefaultTerminal,
    screen: &mut Screen,
    root: &std::path::Path,
    project: &str,
    continue_session: bool,
) -> Result<Conversation, Error> {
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
                let notice = feedback(&screen.handlers, "startup", &error).await;
                transcript::text(&mut screen.transcript, &notice);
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
        extensions::text(&mut screen.builtins, &[name, args])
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
async fn worker_workflow(
    screen: &mut Screen,
    workspace: (&std::path::Path, &str, &str, &Conversation),
    request: (Command, &str, &str),
    client: &reqwest::Client,
    port: Option<u16>,
) -> Result<bool, Error> {
    let (root, project, id, conversation) = workspace;
    let (command, original, args) = request;
    if matches!(
        command,
        Command::Spawn | Command::Worker | Command::WorkerSteer | Command::Workers
    ) {
        let Some(action) = worker_policy(screen, original, args).await else {
            return Ok(true);
        };
        let checkpoint = action.strip_prefix("checkpoint ");
        let route = match checkpoint {
            Some(next) => next,
            None => &action,
        };
        let Ok(step @ (Command::Spawn | Command::Worker | Command::WorkerSteer | Command::Workers)) =
            clap::ValueEnum::from_str(route, false)
        else {
            invalid_action(screen, "agent.scm", &action);
            return Ok(true);
        };
        if checkpoint.is_some() {
            sessions::save(root, project, id, conversation).await?;
        }
        worker_action(screen, route, step, args, client, port).await?;
        return Ok(true);
    }

    Ok(false)
}
fn draw_initial(
    resume: bool,
    terminal: &mut ratatui::DefaultTerminal,
    screen: &mut Screen,
) -> Result<(), Error> {
    if resume {
        draw(terminal, screen, true)?;
    }
    Ok(())
}

async fn session(
    jobs: jobs::Registry,
    terminal: &mut ratatui::DefaultTerminal,
    port: Option<u16>,
    extensions_dir: Option<std::path::PathBuf>,
    continue_session: bool,
) -> Result<(), Error> {
    let (root, extensions, project) = locations(extensions_dir, port)?;
    let mut id = session_id()?;
    let mut events = event::EventStream::new();
    let mut screen = new_screen(&extensions, jobs)?;
    draw_initial(continue_session, terminal, &mut screen)?;
    let policy = reqwest::redirect::Policy::none();
    let client = reqwest::Client::builder().redirect(policy).build()?;
    let mut conversation =
        startup(terminal, &mut screen, &root, &project, continue_session).await?;
    loop {
        let owner = conversation
            .cache_key
            .get_or_insert_with(|| format!("pank-{id}"));
        workers::select(&mut screen.workers, owner);
        workers::deliver(&mut screen.workers, &mut screen.transcript);
        let Some(draft) = next_message(terminal, &mut events, &mut screen).await? else {
            break;
        };
        let Some(draft) = command_alias(&mut screen, draft).await else {
            continue;
        };
        let (route, args) = route_message(&mut screen, &draft);
        let command: Command =
            clap::ValueEnum::from_str(&route, false).map_err(io::Error::other)?;
        let workspace = (root.as_path(), project.as_str(), id.as_str(), &conversation);
        let worker = (command, route.as_str(), args);
        if worker_workflow(&mut screen, workspace, worker, &client, port).await? {
            continue;
        }
        if instruction_command(&mut screen, &mut conversation, command).await {
            continue;
        }
        let previous = conversation.omitted.clone();
        if let Some(notice) = context_command(
            &screen.handlers,
            &mut conversation,
            command,
            args,
            &screen.footer.metrics,
        )
        .await
        {
            transcript::text(&mut screen.transcript, &notice);
            transcript::newline(&mut screen.transcript);
            if previous != conversation.omitted
                && let Err(error) = sessions::save(&root, &project, &id, &conversation).await
            {
                let warning = feedback(&screen.handlers, "selection", &error).await;
                transcript::text(&mut screen.transcript, &warning);
            }
            continue;
        }
        if local_action(
            (command, &route, args),
            terminal,
            &mut screen,
            &mut events,
            &client,
            port,
        )
        .await?
        {
            continue;
        }
        let arguments = args.to_owned();
        let Some(draft) = session_action(
            terminal,
            (draft, command, arguments, route),
            &mut screen,
            &mut conversation,
            &mut id,
            &root,
            &project,
        )
        .await?
        else {
            continue;
        };
        conversation
            .cache_key
            .get_or_insert_with(|| format!("pank-{id}"));
        transcript::user(&mut screen.transcript, &draft);
        let start = conversation.history.len();
        let user = serde_json::json!({"role":"user","content":draft});
        conversation.history.push(user);
        let request = Some(&mut conversation);
        if reply(terminal, &mut screen, &mut events, request, &client, port).await? {
            if let Err(error) = sessions::save(&root, &project, &id, &conversation).await {
                let notice = feedback(&screen.handlers, "save", &error).await;
                transcript::text(&mut screen.transcript, &notice);
            }
        } else {
            conversation.history.truncate(start);
            conversation.omitted = previous;
        }
    }
    Ok(())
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
        let registry = jobs::Registry::default();
        let owned = std::sync::Arc::clone(&registry);
        let result = session(owned, &mut terminal, port, extensions_dir, continue_session).await;
        jobs::shutdown(&registry).await;
        result
    }
    .await;
    let clear = herdr::write(State::Clear);
    let cleanup = crossterm::execute!(
        io::stdout(),
        event::PopKeyboardEnhancementFlags,
        event::DisableMouseCapture,
        event::DisableBracketedPaste
    );
    ratatui::try_restore()?;
    cleanup?;
    clear?;
    result
}
