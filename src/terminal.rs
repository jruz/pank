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
use ratatui::{layout, style::Stylize as _, widgets};
use std::{io, time::Duration};
use tokio::sync::mpsc;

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
                return ratatui::text::Line::from(format!(" {text}")).fg(color);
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

async fn instruction_command(
    screen: &mut Screen,
    conversation: &mut Conversation,
    command: &str,
) -> bool {
    let notice = match command {
        "instructions" => instructions::report(&conversation.instructions),
        "reload" => match load_instructions(screen).await {
            Ok(snapshot) => {
                conversation.instructions = snapshot;
                let report = instructions::report(&conversation.instructions);
                format!("Instructions reloaded. {report}")
            }
            Err(error) => format!("Reload failed; instructions unchanged: {error}"),
        },
        _ => return false,
    };
    transcript::text(&mut screen.transcript, &notice);
    transcript::text(&mut screen.transcript, "\n");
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
    transcript::text(&mut screen.transcript, "\n");
    None
}

fn context_command(
    conversation: &mut Conversation,
    command: &str,
    metrics: &chat::Metrics,
) -> Option<String> {
    let mut words = command.split_whitespace();
    let include = match words.next()? {
        "usage" => {
            let report = chat::usage_report(conversation, metrics);
            return Some(report);
        }
        "cache" => {
            let report = chat::cache_report(metrics);
            return Some(report);
        }
        "context" => {
            let report = context::report(conversation);
            return Some(report);
        }
        "omit" => false,
        "restore" => true,
        _ => return None,
    };
    let number = words.next().map(str::parse::<usize>);
    if let Some(Ok(turn)) = number
        && words.next().is_none()
    {
        let completed = context::turns(conversation);
        let notice = context::select(conversation, turn, include, completed);
        return Some(notice);
    }
    let hint = "Choose a completed turn: /omit N or /restore N.".to_owned();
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
        line.insert_str(0, "Press Esc again to stop background jobs | ");
    }
    if screen.native_mouse {
        line.insert_str(0, "Native selection | Alt+M to scroll | ");
    }
    if screen.exit_until.is_some() {
        line.insert_str(0, "Press Ctrl-C again to exit | ");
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
    let mut prompt = widgets::Paragraph::new(content)
        .scroll((editor_offset, 0))
        .fg(colors.text);
    if boxed {
        let border_style = ratatui::style::Style::default().fg(colors.border);
        let inset = widgets::Padding::horizontal(padding);
        let block = widgets::Block::bordered()
            .padding(inset)
            .border_type(widgets::BorderType::Rounded)
            .border_style(border_style);
        prompt = prompt.block(block);
    }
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
    terminal.draw(|frame| {
        let constraints = [
            layout::Constraint::Fill(1),
            layout::Constraint::Length(gap),
            layout::Constraint::Length(activity_height),
            layout::Constraint::Length(height),
            layout::Constraint::Length(footer_height),
        ];
        let rect = frame.area();
        let [body, _gap, above, editor, bar] = layout::Layout::vertical(constraints).areas(rect);
        if loading {
            let notice = widgets::Paragraph::new(" Loading conversation\u{2026}").cyan();
            frame.render_widget(notice, body);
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
        let indicator = widgets::Paragraph::new(activity);
        frame.render_widget(indicator, above);
        frame.render_widget(prompt, editor);
        if cursor_x < editor.width
            && cursor_y < editor.height
            && !modal::open(&screen.transcript.tools)
        {
            let position = (editor.x + cursor_x, editor.y + cursor_y);
            frame.set_cursor_position(position);
        }
        let status = widgets::Paragraph::new(footer);
        frame.render_widget(status, bar);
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
        () = extensions::changed(&mut screen.builtins,&["/help", ""]) => return Ok(Action::Refresh),
        () = extensions::changed(&mut screen.bindings,&["Enter","false","false","false","chat","idle","sample","false","false"]) => return Ok(Action::Refresh),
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
        steer_worker(screen);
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

fn steer_worker(screen: &mut Screen) {
    let message = editor::take(&mut screen.editor);
    if let Some((_, text)) = message.trim().split_once(char::is_whitespace) {
        let args = text.trim();
        let notice = match workers::command(&screen.workers, "worker-steer", args) {
            Ok(value) => value,
            Err(error) => error.to_string(),
        };
        transcript::text(&mut screen.transcript, &format!("\n{notice}\n"));
    }
}

async fn worker_action(
    screen: &mut Screen,
    route: &str,
    args: &str,
    client: &reqwest::Client,
    port: Option<u16>,
) -> Result<(), Error> {
    let notice = match route {
        "spawn" if args.is_empty() => "Usage: /spawn task".to_owned(),
        "spawn" => {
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
        _ => match workers::command(&screen.workers, route, args) {
            Ok(value) => value,
            Err(error) => error.to_string(),
        },
    };
    transcript::text(&mut screen.transcript, &notice);
    transcript::text(&mut screen.transcript, "\n");
    Ok(())
}

async fn local_action(
    command: &str,
    terminal: &mut ratatui::DefaultTerminal,
    screen: &mut Screen,
    events: &mut event::EventStream,
    client: &reqwest::Client,
    port: Option<u16>,
) -> Result<bool, Error> {
    match command {
        value if value.split_whitespace().next() == Some("preview") => {
            let state = value.trim_start_matches("preview").trim();
            let directory = screen.handlers.parent();
            let card = chat::preview(directory, state).await;
            transcript::text(&mut screen.transcript, &card);
            transcript::text(&mut screen.transcript, "\n");
        }
        "jobs" => {
            let list = jobs::list(&screen.jobs).await;
            transcript::text(&mut screen.transcript, &list);
            transcript::text(&mut screen.transcript, "\n");
        }
        value if matches!(value.split_whitespace().next(), Some("job" | "stop-job")) => {
            let mut words = value.split_whitespace();
            let stop = words.next() == Some("stop-job");
            let message = match (words.next().map(str::parse::<u64>), words.next()) {
                (Some(Ok(id)), None) if stop => jobs::stop(&screen.jobs, id).await,
                (Some(Ok(id)), None) => jobs::status(&screen.jobs, id).await,
                _ => "Usage: /job N or /stop-job N".to_owned(),
            };
            transcript::text(&mut screen.transcript, &message);
            transcript::text(&mut screen.transcript, "\n");
        }
        "review" => {
            transcript::text(&mut screen.transcript, "Staged review: ");
            reply(terminal, screen, events, None, client, port).await?;
        }
        _ => return Ok(false),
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
    let line = match pank::hooks::invoke(&path, source, "on-event", &args).await {
        Ok(None) => return,
        Ok(Some(text)) if event == "job_complete" => {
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
                    transcript::text(&mut screen.transcript," [cancelled]");
                    return Ok(false);
                }
                Action::Steer(message) => {
                    if reviewing {
                        editor::restore(&mut screen.editor, message);
                        transcript::text(&mut screen.transcript,"Isolated reviews cannot be steered.\n");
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
                            let notice = format!("\nPaused at the request limit ({limit}). Tool results retained. Send a message to continue.\n");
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
    message: (String, String),
    screen: &mut Screen,
    conversation: &mut Conversation,
    id: &mut String,
    root: &std::path::Path,
    project: &str,
) -> Result<Option<String>, Error> {
    let (draft, route) = message;
    let command = route.trim();
    match command {
        "new" => {
            reset(screen, conversation, id).await?;
        }
        "sessions" => {
            let notice = match sessions::list(root, project).await {
                Ok(list) => list,
                Err(error) => format!("Cannot list sessions: {error}"),
            };
            transcript::text(&mut screen.transcript, &notice);
            transcript::text(&mut screen.transcript, "\n");
        }
        value if value.split_whitespace().next() == Some("resume") => {
            draw(terminal, screen, true)?;
            let selected = value.trim_start_matches("resume").trim();
            match sessions::load(root, project, selected).await {
                Ok(mut saved) => {
                    if !reset(screen, conversation, id).await? {
                        return Ok(None);
                    }
                    saved.instructions = std::mem::take(&mut conversation.instructions);
                    *conversation = saved;
                    replay_session(terminal, screen, conversation)?;
                }
                Err(error) => {
                    let notice = format!("Cannot resume: {error}\n");
                    transcript::text(&mut screen.transcript, &notice);
                }
            }
        }
        "continue" | "handoff" => {
            let source = extensions::source(Extension::Handoff);
            let original = format!("/{command}");
            let args = [original.as_str()];
            let prompt = pank::hooks::invoke(&screen.handoff, source, "handoff", &args).await;
            let prompt = match prompt {
                Ok(Some(value)) if !value.trim().is_empty() => value,
                _ => {
                    transcript::text(
                        &mut screen.transcript,
                        "Missing or invalid handoff prompt. Session unchanged.\n",
                    );
                    return Ok(None);
                }
            };
            if command == "continue" {
                if !editor::draft(&screen.editor).is_empty() {
                    transcript::text(
                        &mut screen.transcript,
                        "Finish pending messages before /continue.\n",
                    );
                    return Ok(None);
                }
                if !valid_plan().await {
                    transcript::text(
                        &mut screen.transcript,
                        "Need a readable, nonempty PLAN.md. Session unchanged.\n",
                    );
                    return Ok(None);
                }
                if !conversation.history.is_empty()
                    && let Err(error) = sessions::save(root, project, id, conversation).await
                {
                    let warning = format!("Could not checkpoint; session unchanged: {error}\n");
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
        _ => {
            let next = Some(draft);
            return Ok(next);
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
            let notice = format!("Session unchanged: {error}\n");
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
                let notice = format!("{error}. Starting fresh.\n");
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

async fn session(
    jobs: jobs::Registry,
    terminal: &mut ratatui::DefaultTerminal,
    port: Option<u16>,
    extensions_dir: Option<std::path::PathBuf>,
    continue_session: bool,
) -> Result<(), Error> {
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
    let mut id = session_id()?;
    let mut events = event::EventStream::new();
    let mut screen = new_screen(&extensions, jobs)?;
    if continue_session {
        draw(terminal, &mut screen, true)?;
    }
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
        let routed = format!("{route} {args}");
        let command = routed.trim();
        if matches!(
            route.as_str(),
            "spawn" | "workers" | "worker" | "worker-steer"
        ) {
            if route == "spawn" {
                sessions::save(&root, &project, &id, &conversation).await?;
            }
            worker_action(&mut screen, &route, args, &client, port).await?;
            continue;
        }
        if instruction_command(&mut screen, &mut conversation, command).await {
            continue;
        }
        let previous = conversation.omitted.clone();
        if let Some(notice) = context_command(&mut conversation, command, &screen.footer.metrics) {
            transcript::text(&mut screen.transcript, &notice);
            transcript::text(&mut screen.transcript, "\n");
            if previous != conversation.omitted
                && let Err(error) = sessions::save(&root, &project, &id, &conversation).await
            {
                let warning = format!("Cannot save selection: {error}\n");
                transcript::text(&mut screen.transcript, &warning);
            }
            continue;
        }
        if local_action(command, terminal, &mut screen, &mut events, &client, port).await? {
            continue;
        }
        let Some(draft) = session_action(
            terminal,
            (draft, routed),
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
                let notice = format!("\nCannot save conversation: {error}");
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
