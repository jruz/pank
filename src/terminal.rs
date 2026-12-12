use crate::{
    editor::{Action, Editor},
    extensions::{Extension, Renderer, Settings},
    footer,
    herdr::{Reporter, State},
    theme,
    transcript::{self, Transcript},
};
use crossterm::event;
use futures_util::StreamExt as _;
use pank::{chat, config, context::{self,Conversation}, instructions, jobs, sessions};
use ratatui::{layout, style::Stylize as _, widgets};
use std::{collections::VecDeque, io, time::Duration};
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
    commands: std::path::PathBuf,
    editor: Editor,
    footer: footer::Footer,
    handlers: std::path::PathBuf,
    handoff: std::path::PathBuf,
    instructions: std::path::PathBuf,
    jobs: jobs::Registry,
    prompt: Renderer,
    queued: VecDeque<String>,
    reporter: Reporter,
    responses: Renderer,
    settings: Settings,
    spinner: usize,
    state: State,
    status: Renderer,
    theme: Renderer,
    transcript: Transcript,
}

impl Screen {
    fn new(extensions: &std::path::Path, jobs: jobs::Registry) -> io::Result<Self> {
        Ok(Self {
            instructions: extensions.join(Extension::Instructions.file()),
            handlers: extensions.join(Extension::Tools.file()),
            handoff: extensions.join(Extension::Handoff.file()),
            commands: extensions.join(Extension::Commands.file()),
            jobs,
            prompt: Renderer::new(extensions, Extension::Prompt),
            transcript: Transcript::default(),
            editor: Editor::default(),
            queued: VecDeque::new(),
            spinner: 0,
            footer: footer::new(&std::env::current_dir()?),
            settings: Settings::new(extensions)?,
            reporter: Reporter::default(),
            responses: Renderer::new(extensions, Extension::Responses),
            state: State::Idle,
            status: Renderer::new(extensions, Extension::Status),
            theme: Renderer::new(extensions, Extension::Theme),
        })
    }

    fn phase(&self) -> &'static str {
        if self.state == State::Working {
            "streaming"
        } else {
            "idle"
        }
    }

    async fn reload_provider(&mut self) {
        if self.settings.refresh().await {
            self.footer.metrics = chat::Metrics::default();
        }
    }
}

fn activity(screen: &Screen, visible: usize) -> Vec<ratatui::text::Line<'static>> {
    let mut lines = Vec::new();
    if screen.state == State::Working {
        let frames =
            "\u{280b}\u{2819}\u{2839}\u{2838}\u{283c}\u{2834}\u{2826}\u{2827}\u{2807}\u{280f}";
        let glyph = frames
            .chars()
            .nth(screen.spinner.rem_euclid(10))
            .unwrap_or('*');
        let text = format!(" {glyph} Working...  Ctrl-C cancel");
        lines.push(ratatui::text::Line::from(text).cyan());
    }
    let total = screen.queued.len();
    for (index, message) in screen
        .queued
        .iter()
        .enumerate()
        .skip(total.saturating_sub(visible))
    {
        let preview = message.replace(['\n', '\r'], " ");
        let text = format!(" Queued {}/{total}: {preview}", index + 1);
        lines.push(ratatui::text::Line::from(text).yellow());
    }
    lines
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
        "/instructions" => instructions::report(&conversation.instructions),
        "/reload" => match load_instructions(screen).await {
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
    let source = Extension::Commands.source();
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
        "/usage" => return Some(chat::usage_report(conversation, metrics)),
        "/cache" => return Some(chat::cache_report(metrics)),
        "/context" => return Some(context::report(conversation)),
        "/omit" => false,
        "/restore" => true,
        _ => return None,
    };
    let number = words.next().and_then(|value| value.parse::<usize>().ok());
    if let Some(turn) = number
        && words.next().is_none()
    {
        return Some(context::select(conversation,turn,include,context::turns(conversation)));
    }
    Some("Choose a completed turn: /omit N or /restore N.".to_owned())
}

fn draw(terminal: &mut ratatui::DefaultTerminal, screen: &mut Screen) -> Result<(), Error> {
    let area = terminal.size()?;
    let rendered = screen.prompt.text(&[screen.editor.draft()]);
    let boxed = area.height >= 4 && area.width >= 4;
    let border = if boxed { 2 } else { 0 };
    let width = usize::from(area.width.saturating_sub(border));
    let (content, caret) = screen.editor.layout(rendered, width);
    let total = u16::try_from(content.lines().count())?;
    let limit = area.height.midpoint(0).max(border + 1);
    let height = total.saturating_add(border).min(limit);
    let editor_offset = u16::try_from(caret + 1)?.saturating_sub(height - border);
    let mut prompt = widgets::Paragraph::new(content)
        .scroll((editor_offset, 0))
        .cyan();
    if boxed {
        prompt = prompt.block(widgets::Block::bordered().border_type(widgets::BorderType::Rounded));
    }
    let busy = screen.state == State::Working;
    let remaining = area.height.saturating_sub(height + 1 + u16::from(busy));
    let queue_height = u16::try_from(screen.queued.len())?.min(remaining.min(4));
    let activity = activity(screen, usize::from(queue_height));
    let activity_height = queue_height + u16::from(busy);
    let palette = screen.theme.text(&[]);
    let colors = theme::parse(&palette)?;
    let prompt = prompt.fg(colors.border);
    let args = footer::args(&screen.footer,screen.phase(), screen.settings.active());
    let values = args.iter().map(String::as_str).collect::<Vec<_>>();
    let mut line = screen.status.text(&values);
    if screen.responses.failed() {
        line.insert_str(0, "Responses error | ");
    }
    if screen.theme.failed() {
        line.insert_str(0, "Theme error | ");
    }
    if screen.status.failed() {
        line.insert_str(0, "Status error \u{b7} ");
    }
    if screen.prompt.failed() {
        line.insert_str(0, "Prompt error \u{b7} ");
    }
    if let Some(reason) = screen.settings.error() {
        line.insert_str(0, &format!("Provider error: {reason} | "));
    }
    if screen.transcript.hidden {
        line.insert_str(0, "Tool text hidden | ");
    }
    let footer = footer::styled(&line);
    let footer_height = u16::try_from(footer.height())?.min(remaining.saturating_sub(queue_height));
    terminal.draw(|frame| {
        let constraints = [
            layout::Constraint::Fill(1),
            layout::Constraint::Length(activity_height),
            layout::Constraint::Length(height),
            layout::Constraint::Length(footer_height),
        ];
        let rect = frame.area();
        let [body, above, editor, bar] = layout::Layout::vertical(constraints).areas(rect);
        theme::render(
            frame,
            body,
            &screen.transcript,
            &colors,
            &mut screen.responses,
        );
        frame.render_widget(widgets::Paragraph::new(activity), above);
        frame.render_widget(prompt, editor);
        let status = widgets::Paragraph::new(footer);
        frame.render_widget(status, bar);
        if crate::modal::open(&screen.transcript.tools) {crate::modal::render(frame,&mut screen.transcript.tools);}
    })?;
    Ok(())
}

async fn input(events: &mut event::EventStream, screen: &mut Screen) -> Result<Action, Error> {
    let prompt_args = [screen.editor.draft()];
    let args = footer::args(&screen.footer,screen.phase(), screen.settings.active());
    let status_args = args.iter().map(String::as_str).collect::<Vec<_>>();
    let next = tokio::select! {
        _tick = screen.footer.refresh.tick() => {
            footer::update(&mut screen.footer).await;
            if screen.state != State::Working {
                screen.reload_provider().await;
            }
            return Ok(Action::Refresh);
        },
        () = screen.responses.changed(&["sample", "80"]) => return Ok(Action::Refresh),
        () = screen.theme.changed(&[]) => return Ok(Action::Refresh),
        () = screen.status.changed(&status_args) => return Ok(Action::Refresh),
        () = screen.prompt.changed(&prompt_args) => return Ok(Action::Refresh),
        event = events.next() => event,
    };
    let event = next.ok_or(Error::Disconnected)??;
    if let event::Event::Key(key) = &event
        && key.kind != event::KeyEventKind::Release
        && key.code == event::KeyCode::Char('o')
        && key.modifiers.contains(event::KeyModifiers::ALT)
    {
        transcript::toggle(&mut screen.transcript);
        return Ok(Action::Refresh);
    }
    if crate::modal::handle(&mut screen.transcript.tools,&event) {return Ok(Action::Refresh);}
    match screen.editor.handle(event) {
        Action::Submit(message) if message.starts_with("/tools ") && crate::modal::command(&mut screen.transcript.tools,&message)=>Ok(Action::Refresh),
        Action::Submit(message) if message.trim() == "/toggle-tools" => {
            transcript::toggle(&mut screen.transcript);
            Ok(Action::Refresh)
        }
        action @ (Action::Cancel | Action::Refresh | Action::Submit(_)) => Ok(action),
    }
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
        value if value.split_whitespace().next() == Some("/preview") => {
            let state = value.trim_start_matches("/preview").trim();
            let directory = screen.handlers.parent();
            let card = chat::preview(directory, state).await;
            let row = chat::Update::Tool(card);
            transcript::append(&mut screen.transcript, row);
        }
        "/jobs" => {
            let list = jobs::list(&screen.jobs).await;
            transcript::text(&mut screen.transcript, &list);
            transcript::text(&mut screen.transcript, "\n");
        }
        value if matches!(value.split_whitespace().next(), Some("/job" | "/stop-job")) => {
            let mut words = value.split_whitespace();
            let stop = words.next() == Some("/stop-job");
            let message = match (words.next().map(str::parse::<u64>), words.next()) {
                (Some(Ok(id)), None) if stop => jobs::stop(&screen.jobs, id).await,
                (Some(Ok(id)), None) => jobs::status(&screen.jobs, id).await,
                _ => "Usage: /job N or /stop-job N".to_owned(),
            };
            transcript::text(&mut screen.transcript, &message);
            transcript::text(&mut screen.transcript, "\n");
        }
        "/review" => {
            transcript::text(&mut screen.transcript, "Staged review: ");
            reply(terminal, screen, events, None, client, port).await?;
        }
        "/toggle-tools" => transcript::toggle(&mut screen.transcript),
        _ => return Ok(false),
    }
    Ok(true)
}

async fn next_message(
    terminal: &mut ratatui::DefaultTerminal,
    events: &mut event::EventStream,
    screen: &mut Screen,
) -> Result<Option<String>, Error> {
    screen.reload_provider().await;
    loop {
        if screen.settings.error().is_none()
            && let Some(message) = screen.queued.pop_front()
        {
            return Ok(Some(message));
        }
        // Only publish the outcome when waiting for input, never between queued turns.
        crate::herdr::publish(&mut screen.reporter,
            if screen.settings.error().is_some() && !screen.queued.is_empty() {
                State::Error
            } else {
                screen.state
            },
        )?;
        draw(terminal, screen)?;
        match input(events, screen).await? {
            Action::Cancel => return Ok(None),
            Action::Refresh => {}
            Action::Submit(message) => {
                screen.reload_provider().await;
                if screen.settings.error().is_some() {
                    screen.editor.restore(message);
                    continue;
                }
                return Ok(Some(message));
            }
        }
    }
}

async fn reply(
    terminal: &mut ratatui::DefaultTerminal,
    screen: &mut Screen,
    events: &mut event::EventStream,
    request: Option<&mut Conversation>,
    client: &reqwest::Client,
    port: Option<u16>,
) -> Result<bool, Error> {
    let (sender, mut receiver) = mpsc::channel(32);
    let provider = screen.settings.active().clone();
    let path = screen.handlers.clone();
    let registry = std::sync::Arc::clone(&screen.jobs);
    let mut pending = std::pin::pin!(async {
        if let Some(history) = request {
            let handlers = Some(path.as_path());
            chat::send_with_handlers(
                client, port, &provider, history, &sender, handlers, &registry,
            )
            .await
            .map(Some)
        } else {
            chat::review(client, port, &provider, &sender)
                .await
                .map(|()| None)
        }
    });

    let mut animation = tokio::time::interval(Duration::from_millis(100));
    animation.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    screen.state = State::Working;
    crate::herdr::publish(&mut screen.reporter,State::Working)?;
    loop {
        draw(terminal, screen)?;
        tokio::select! {
            _tick = animation.tick() => screen.spinner = screen.spinner.wrapping_add(1),
            action = input(events, screen) => match action? {
                Action::Cancel => {
                    screen.state = State::Idle;
                    transcript::text(&mut screen.transcript," [cancelled]");
                    return Ok(false);
                }
                Action::Submit(message) => screen.queued.push_back(message),
                Action::Refresh => {}
            },
            Some(delta)=receiver.recv()=>transcript::append(&mut screen.transcript,delta),
            result=&mut pending=>{
                receiver.close();
                while let Some(delta)=receiver.recv().await {
                    transcript::append(&mut screen.transcript,delta);
                }
                match result {
                    Ok(Some(metrics)) => screen.footer.metrics = metrics,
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
    draft: String,
    screen: &mut Screen,
    conversation: &mut Conversation,
    id: &mut String,
    root: &std::path::Path,
    project: &str,
) -> Result<Option<String>, Error> {
    let command = draft.trim();
    match command {
        "/new" => {
            reset(screen, conversation, id).await?;
        }
        "/sessions" => {
            let notice = match sessions::list(root, project).await {
                Ok(list) => list,
                Err(error) => format!("Cannot list sessions: {error}"),
            };
            transcript::text(&mut screen.transcript, &notice);
            transcript::text(&mut screen.transcript, "\n");
        }
        value if value.split_whitespace().next() == Some("/resume") => {
            let selected = value.trim_start_matches("/resume").trim();
            match sessions::load(root, project, selected).await {
                Ok(mut saved) => {
                    if !reset(screen, conversation, id).await? {
                        return Ok(None);
                    }
                    saved.instructions = std::mem::take(&mut conversation.instructions);
                    *conversation = saved;
                    replay_session(screen, conversation);
                }
                Err(error) => {
                    let notice = format!("Cannot resume: {error}\n");
                    transcript::text(&mut screen.transcript, &notice);
                }
            }
        }
        "/continue" | "/handoff" => {
            let source = Extension::Handoff.source();
            let args = [command];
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
            if command == "/continue" {
                if !screen.queued.is_empty() || !screen.editor.draft().is_empty() {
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
            return Ok(Some(prompt));
        }
        _ => return Ok(Some(draft)),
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

fn replay_session(screen: &mut Screen, conversation: &Conversation) {
    screen.transcript = transcript::replay(&conversation.history);
    crate::modal::replay(&mut screen.transcript.tools,&conversation.history);
    transcript::text(&mut screen.transcript, "Resumed conversation.\n\n");
}

async fn startup(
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
                replay_session(screen, &conversation);
            }
            Err(sessions::Error::NotFound) => transcript::text(
                &mut screen.transcript,
                "No saved conversation in this project. Starting fresh.\n",
            ),
            Err(error) => return Err(Error::Sessions(error)),
        }
    }
    conversation.instructions = load_instructions(screen).await?;
    Ok(conversation)
}

async fn session(
    jobs: jobs::Registry,
    terminal: &mut ratatui::DefaultTerminal,
    port: Option<u16>,
    extensions_dir: Option<std::path::PathBuf>,
    continue_session: bool,
) -> Result<(), Error> {
    let policy = reqwest::redirect::Policy::none();
    let client = reqwest::Client::builder().redirect(policy).build()?;
    let directory = config::directory()?;
    let root = directory.join("sessions");
    let extensions = extensions_dir.unwrap_or(directory);
    let project = match port {
        None => config::project()?,
        Some(value) => format!("fixture-{value}"),
    };
    let mut id = session_id()?;
    let mut events = event::EventStream::new();
    let mut screen = Screen::new(&extensions, jobs)?;
    let mut conversation = startup(&mut screen, &root, &project, continue_session).await?;
    loop {
        let Some(draft) = next_message(terminal, &mut events, &mut screen).await? else {
            break;
        };
        if instruction_command(&mut screen, &mut conversation, draft.trim()).await {
            continue;
        }
        let Some(draft) = command_alias(&mut screen, draft).await else {
            continue;
        };
        let previous = conversation.omitted.clone();
        if let Some(notice) =
            context_command(&mut conversation, draft.trim(), &screen.footer.metrics)
        {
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
        let command = draft.trim();
        if local_action(command, terminal, &mut screen, &mut events, &client, port).await? {
            continue;
        }
        let Some(draft) = session_action(
            draft,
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
        if reply(
            terminal,
            &mut screen,
            &mut events,
            Some(&mut conversation),
            &client,
            port,
        )
        .await?
        {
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
    let clear = crate::herdr::write(State::Clear);
    let cleanup = crossterm::execute!(
        io::stdout(),
        event::PopKeyboardEnhancementFlags,
        event::DisableBracketedPaste
    );
    ratatui::try_restore()?;
    cleanup?;
    clear?;
    result
}
