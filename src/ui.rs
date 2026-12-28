use crate::{
    chat, context,
    delay::{self, Delay},
    editor, feedback, herdr, measurements, modal, picker, requests, retry, session, sessions,
    tool_log, transcript,
};
use std::{path, time};
use tokio::time as clock;

pub enum Status {
    Failed(String),
    Pending,
    Ready,
    Unavailable,
}

pub struct Model {
    pub agents: usize,
    pub copied_until: Option<clock::Instant>,
    pub editor: editor::Editor,
    pub exit_until: Option<clock::Instant>,
    pub facts: serde_json::Value,
    pub feedback: feedback::Feedback,
    pub hook: Option<crate::hook_activity::Status>,
    pub measurements: measurements::Measurements,
    pub metrics: chat::Metrics,
    pub native_mouse: bool,
    pub palette: Option<editor::Palette>,
    pub path: String,
    pub processes: usize,
    pub provider_revision: usize,
    pub published: serde_json::Map<String, serde_json::Value>,
    pub refreshing: Option<crate::provider::Provider>,
    pub request_revision: usize,
    pub requesting: Option<crate::provider::Provider>,
    pub scroll_label: Option<ratatui::layout::Rect>,
    pub selection: crate::selection::Selection,
    pub session: Option<String>,
    pub spinner: usize,
    pub spinner_enabled: bool,
    pub state: herdr::State,
    pub status: Status,
    pub stop_until: Option<clock::Instant>,
    pub stop_workers: bool,
    pub transcript: transcript::Transcript,
    pub worker_calls: Vec<tool_log::Worker>,
    pub worker_jobs: usize,
    pub worker_tools: usize,
}

pub struct Key {
    pub name: String,
    pub now: clock::Instant,
    pub shortcut: editor::Shortcut,
}

pub struct Arrangement {
    pub editor: editor::Geometry,
    pub messages: feedback::Viewport,
    pub scroll: transcript::Scroll,
    pub scroll_label: Option<ratatui::layout::Rect>,
    pub surface: Option<ratatui::buffer::Buffer>,
    pub tools: modal::Scroll,
}

pub enum Message<'data> {
    Activity(session::Activity),
    Agent(session::Event),
    Animate,
    Begin(&'data crate::provider::Provider),
    Cancelled(String),
    ContextChanged(Vec<context::Turn>),
    ContextFailed(String),
    ContextOpened(Vec<context::Turn>),
    CopyExpired,
    Dequeue(&'data str),
    ExitExpired,
    Facts(serde_json::Value),
    Feedback(&'data str),
    Key(Key),
    Latest,
    Layout(Arrangement),
    PaletteChosen(Key),
    Paste(String),
    ProviderChanged,
    Published(String, serde_json::Value),
    Queue(&'data str),
    QuotasExpired(&'data str),
    Refresh,
    Replay(&'data [serde_json::Value], &'data str),
    Reset,
    Restore(String),
    RestoredUsage(Option<u32>, &'data [requests::Record]),
    Retain(String),
    Select(crate::selection::Action, ratatui::layout::Position),
    SendFailed(String),
    Sending(&'data str),
    Session(&'data str),
    SessionsListed(Result<Vec<sessions::Entry>, String>),
    SessionsOpened(String),
    Spinner(bool),
    Status(Result<chat::Metrics, String>),
    StatusPending(&'data crate::provider::Provider),
    StopExpired,
    ToolHistory(&'data [serde_json::Value]),
    ToolNotice(String),
    ToolOperations(&'data crate::operation::Calls),
    User(&'data str),
    Wheel(editor::Wheel, ratatui::layout::Position),
}

pub enum TurnOutcome {
    Cancelled,
    Completed(String),
    Failed,
    StreamFailed {
        failure: crate::diagnostics::Failure,
        reader: String,
    },
}

pub enum Effect {
    Copy(String),
    Dispatch(editor::Action),
    End(TurnOutcome),
    JobNotice { shown: bool, text: String },
    Mouse(bool),
    None,
    Queue(String),
    SelectModel(editor::SelectionAction),
    StopJobs,
    StopWorkers,
}

#[must_use]
pub fn init(cwd: &path::Path) -> Model {
    Model {
        hook: None,
        status: Status::Unavailable,
        provider_revision: 0,
        published: serde_json::Map::new(),
        request_revision: 0,
        requesting: None,
        refreshing: None,
        scroll_label: None,
        agents: 0,
        editor: editor::Editor::default(),
        palette: None,
        copied_until: None,
        exit_until: None,
        feedback: feedback::Feedback::default(),
        facts: serde_json::json!({}),
        measurements: measurements::Measurements::default(),
        metrics: chat::Metrics::default(),
        path: cwd.display().to_string(),
        native_mouse: false,
        processes: 0,
        worker_calls: Vec::new(),
        worker_jobs: 0,
        worker_tools: 0,
        selection: crate::selection::Selection::default(),
        session: None,
        spinner: 0,
        spinner_enabled: false,
        state: herdr::State::Idle,
        stop_until: None,
        stop_workers: false,
        transcript: transcript::Transcript::default(),
    }
}

#[must_use]
pub fn phase(model: &Model) -> &'static str {
    if model.state == herdr::State::Working {
        "streaming"
    } else {
        "idle"
    }
}

pub fn delays(model: &Model) -> impl Iterator<Item = (Option<&str>, &Delay)> {
    let main = model
        .transcript
        .delay
        .iter()
        .filter(|_| model.state == herdr::State::Working)
        .map(|delay| (None, delay));
    let workers = model.worker_calls.iter().filter_map(|worker| {
        let delay = worker.delay.as_ref()?;
        let agent = worker.agent.as_str();
        Some((Some(agent), delay))
    });
    main.chain(workers)
}

#[must_use]
pub fn paused(model: &Model) -> bool {
    delays(model).any(|(_, delay)| delay::pause(delay).is_some())
}

#[must_use]
pub fn next_countdown(model: &Model) -> Option<clock::Instant> {
    delays(model)
        .filter_map(|(_, delay)| delay::retry(delay))
        .filter_map(retry::next_change)
        .min()
}

#[must_use]
pub fn newest_calls(model: &Model) -> Vec<tool_log::Call> {
    let history = &model.transcript.tools.log;
    let main = tool_log::current(history, None);
    let workers = model.worker_calls.iter().flat_map(|worker| {
        let name = worker.agent.as_str();
        let agent = Some(name);
        tool_log::current(&worker.history, agent)
    });
    let mut calls = main.chain(workers).collect::<Vec<_>>();
    calls.sort_by_key(|call| {
        let order = tool_log::order(call);
        std::cmp::Reverse(order)
    });
    calls
}

#[must_use]
pub fn reported(model: &Model) -> herdr::State {
    if model.agents > 0 {
        return herdr::State::Working;
    }
    model.state
}

fn filter_palette(model: &mut Model, binding: editor::Binding, name: &str) {
    let Some(palette) = &mut model.palette else {
        return;
    };
    if matches!(binding, editor::Binding::Ignore) {
        return;
    }
    if matches!(binding, editor::Binding::Back) {
        model.palette = None;
    } else if matches!(binding, editor::Binding::Down) {
        palette.offset += 1;
    } else if matches!(binding, editor::Binding::Up) {
        palette.offset -= 1;
    } else {
        editor::handle(&mut palette.query, binding, name);
        palette.offset = 0;
    }
}

fn palette_chosen(model: &mut Model, pressed: Key) -> Effect {
    model.palette = None;
    key(model, pressed)
}

fn delivery(draft: &mut editor::Editor, action: editor::Binding) -> Option<Effect> {
    if matches!(action, editor::Binding::Queue) {
        let message = editor::take(draft);
        let effect = Effect::Queue(message);
        return Some(effect);
    }
    if matches!(action, editor::Binding::Steer) {
        let message = editor::take(draft);
        let steer = editor::Action::Steer(message);
        let effect = Effect::Dispatch(steer);
        return Some(effect);
    }
    None
}

fn key(model: &mut Model, pressed: Key) -> Effect {
    model.exit_until = None;
    model.stop_until = None;
    let (action, consume) = match pressed.shortcut {
        editor::Shortcut::Palette { consume } => {
            if consume {
                editor::take(&mut model.editor);
            }
            let palette = editor::Palette::default();
            model.palette = Some(palette);
            return Effect::None;
        }
        editor::Shortcut::Command(command) => {
            feedback::clear(&mut model.feedback);
            return Effect::Queue(command);
        }
        editor::Shortcut::SelectModel { action, consume } => {
            if consume {
                editor::take(&mut model.editor);
            }
            return Effect::SelectModel(action);
        }
        editor::Shortcut::Key {
            binding,
            consume,
            latest,
        } => {
            if latest {
                transcript::scroll(&mut model.transcript, editor::Binding::Bottom);
            }
            (binding, consume)
        }
    };
    if model.palette.is_some() {
        filter_palette(model, action, &pressed.name);
        return Effect::None;
    }
    if matches!(action, editor::Binding::StopWorkers) {
        return Effect::StopWorkers;
    }
    if matches!(
        action,
        editor::Binding::Interrupt | editor::Binding::StopJobs
    ) {
        let interrupt = matches!(action, editor::Binding::Interrupt);
        model.stop_workers = !interrupt || model.processes == 0;
        if !model.stop_workers || model.agents > 0 {
            let deadline = pressed.now + time::Duration::from_secs(1);
            model.stop_until = Some(deadline);
            feedback::reveal(&mut model.feedback);
        }
        if interrupt {
            return Effect::Dispatch(editor::Action::Cancel);
        }
        return Effect::StopJobs;
    }
    if matches!(action, editor::Binding::ConfirmExit) {
        let deadline = pressed.now + time::Duration::from_secs(2);
        model.exit_until = Some(deadline);
        feedback::reveal(&mut model.feedback);
        return Effect::None;
    }
    if matches!(action, editor::Binding::Exit) {
        return Effect::Dispatch(editor::Action::Exit);
    }
    if matches!(action, editor::Binding::Cancel) {
        return Effect::Dispatch(editor::Action::Cancel);
    }
    if matches!(action, editor::Binding::ToggleMouse) {
        model.native_mouse = !model.native_mouse;
        crate::selection::cancel(&mut model.selection);
        feedback::reveal(&mut model.feedback);
        return Effect::Mouse(model.native_mouse);
    }
    if let Some(effect) = delivery(&mut model.editor, action) {
        return effect;
    }
    match modal::pick(&mut model.transcript.tools, action, &pressed.name) {
        picker::Reaction::Chosen(message) => {
            feedback::clear(&mut model.feedback);
            return Effect::Queue(message);
        }
        picker::Reaction::Handled => return Effect::None,
        picker::Reaction::Ignored => {}
    }
    if modal::handle(&mut model.transcript.tools, action) {
        if consume {
            editor::take(&mut model.editor);
        }
        return Effect::None;
    }
    if feedback::scroll(&mut model.feedback, action)
        || transcript::scroll(&mut model.transcript, action)
    {
        return Effect::None;
    }
    let command = editor::handle(&mut model.editor, action, &pressed.name);
    if matches!(command, editor::Action::Submit(_)) {
        feedback::clear(&mut model.feedback);
    }
    Effect::Dispatch(command)
}

fn record_request(model: &mut Model, metrics: chat::Metrics) {
    if let Some(owner) = &model.requesting {
        measurements::answered(&mut model.measurements, owner, &metrics);
    }
    if model.request_revision == model.provider_revision {
        model.metrics = metrics;
    }
}

fn agent(model: &mut Model, event: session::Event) -> Effect {
    match event {
        session::Event::Update(chat::Update::Switched(provider)) => {
            model.requesting = Some(*provider);
            model.request_revision = model.provider_revision;
        }
        session::Event::Update(delta) => transcript::append(&mut model.transcript, delta),
        session::Event::Progress(metrics) => record_request(model, metrics),
        session::Event::JobsChanged | session::Event::WorkersChanged => {}
        session::Event::Job(notice) => {
            let tools = &model.transcript.tools.log;
            let shown = notice
                .call
                .is_some_and(|call| tool_log::shows(tools, &call));
            return Effect::JobNotice {
                shown,
                text: notice.text,
            };
        }
        session::Event::Finished(Ok(reply)) => {
            record_request(model, reply.metrics);
            model.state = herdr::State::Done;
            transcript::accept(&mut model.transcript);
            let answer = TurnOutcome::Completed(reply.text);
            return Effect::End(answer);
        }
        session::Event::Finished(Err(error)) => {
            model.state = herdr::State::Error;
            let reason = error.to_string();
            if !transcript::fail(&mut model.transcript, &reason) {
                let notice = format!(" [error: {reason}]");
                feedback::prepend(&mut model.feedback, &notice);
            }
            let outcome = match chat::stream_failure(&error) {
                Some((failure, reader)) => TurnOutcome::StreamFailed {
                    failure,
                    reader: reader.to_owned(),
                },
                None => TurnOutcome::Failed,
            };
            return Effect::End(outcome);
        }
    }
    Effect::None
}

fn select(
    model: &mut Model,
    action: crate::selection::Action,
    point: ratatui::layout::Position,
) -> Effect {
    let Some(text) = crate::selection::update(&mut model.selection, action, point) else {
        return Effect::None;
    };
    let deadline = clock::Instant::now() + time::Duration::from_secs(2);
    model.copied_until = Some(deadline);
    feedback::reveal(&mut model.feedback);
    Effect::Copy(text)
}

fn status(model: &mut Model, result: Result<chat::Metrics, String>) {
    match result {
        Ok(metrics) => {
            if let Some(owner) = model.refreshing.take() {
                measurements::limits(&mut model.measurements, &owner, &metrics);
            }
            model.status = if metrics.five_hour.is_some() || metrics.weekly.is_some() {
                Status::Ready
            } else {
                Status::Unavailable
            };
        }
        Err(error) => model.status = Status::Failed(error),
    }
}

fn begin(model: &mut Model, provider: &crate::provider::Provider) {
    let owner = provider.clone();
    model.requesting = Some(owner);
    model.request_revision = model.provider_revision;
    model.transcript.reasoning = false;
    model.transcript.delay = None;
    model.state = herdr::State::Working;
}

fn reset(model: &mut Model) {
    feedback::clear(&mut model.feedback);
    model.measurements.input = None;
    model.measurements.requests.clear();
    model.requesting = None;
    model.state = herdr::State::Idle;
    model.metrics = crate::chat::Metrics::default();
    transcript::reset(&mut model.transcript);
}

fn arrange(model: &mut Model, arrangement: Arrangement) {
    editor::arrange(&mut model.editor, arrangement.editor);
    if let Some(changed) = arrangement.surface {
        crate::selection::replace(&mut model.selection, changed);
    }
    model.feedback.viewport = arrangement.messages;
    model.scroll_label = arrangement.scroll_label;
    model.transcript.scroll = arrangement.scroll;
    modal::arrange(&mut model.transcript.tools, arrangement.tools);
}

fn paste(model: &mut Model, text: &str) {
    model.exit_until = None;
    if let Some(palette) = &mut model.palette {
        let query = text.lines().collect::<Vec<_>>().join(" ");
        editor::insert(&mut palette.query, &query);
        palette.offset = 0;
        return;
    }
    if modal::paste(&mut model.transcript.tools, text) {
        return;
    }
    let value = text.replace("\r\n", "\n").replace('\r', "\n");
    editor::insert(&mut model.editor, &value);
}

fn wheel(model: &mut Model, direction: editor::Wheel, point: ratatui::layout::Position) {
    if modal::open(&model.transcript.tools) {
        modal::wheel(&mut model.transcript.tools, direction);
        return;
    }
    if !feedback::wheel(&mut model.feedback, direction, point) {
        transcript::wheel(&mut model.transcript, direction);
    }
}

pub fn update(model: &mut Model, message: Message<'_>) -> Effect {
    match message {
        Message::Activity(snapshot) => {
            model.agents = snapshot.agents;
            model.processes = snapshot.processes;
            model.worker_calls = snapshot.worker_calls;
            model.worker_jobs = snapshot.worker_jobs;
            model.worker_tools = snapshot.worker_tools;
            model.transcript.tools.workers = snapshot.workers;
            tool_log::refresh(&mut model.transcript.tools.log, snapshot.jobs);
        }
        Message::Agent(event) => return agent(model, event),
        Message::Animate => model.spinner = model.spinner.wrapping_add(1),
        Message::Begin(provider) => begin(model, provider),
        Message::Cancelled(notice) => {
            model.state = herdr::State::Idle;
            tool_log::cancel(&mut model.transcript.tools.log, "Cancelled");
            let reason = notice.trim();
            if !transcript::fail(&mut model.transcript, reason) {
                feedback::prepend(&mut model.feedback, &notice);
            }
        }
        Message::Dequeue(text) => transcript::dequeue(&mut model.transcript, text),
        Message::Queue(message) => {
            let text = message.to_owned();
            transcript::queue(&mut model.transcript, text);
        }
        Message::Retain(text) => {
            transcript::dequeue(&mut model.transcript, &text);
            transcript::user(&mut model.transcript, text, transcript::Delivery::Queued);
        }
        Message::SendFailed(reason) => {
            if !transcript::fail(&mut model.transcript, &reason) {
                feedback::prepend(&mut model.feedback, &reason);
            }
        }
        Message::Sending(message) => {
            let text = message.to_owned();
            transcript::user(&mut model.transcript, text, transcript::Delivery::Sending);
        }
        Message::ContextChanged(turns) => modal::refresh(&mut model.transcript.tools, turns),
        Message::ContextFailed(reason) => modal::warn(&mut model.transcript.tools, reason),
        Message::ContextOpened(turns) => modal::manage(&mut model.transcript.tools, turns),
        Message::Session(id) => {
            let session = id.to_owned();
            model.session = Some(session);
        }
        Message::SessionsListed(listing) => modal::fill(&mut model.transcript.tools, listing),
        Message::SessionsOpened(command) => modal::browse(&mut model.transcript.tools, command),
        Message::CopyExpired => model.copied_until = None,
        Message::ExitExpired => model.exit_until = None,
        Message::Key(pressed) => return key(model, pressed),
        Message::Latest => {
            transcript::scroll(&mut model.transcript, editor::Binding::Bottom);
        }
        Message::Select(action, point) => return select(model, action, point),
        Message::Layout(arrangement) => arrange(model, arrangement),
        Message::Wheel(direction, point) => wheel(model, direction, point),
        Message::Feedback(text) => feedback::prepend(&mut model.feedback, text),
        Message::PaletteChosen(pressed) => return palette_chosen(model, pressed),
        Message::Paste(text) => paste(model, &text),
        Message::QuotasExpired(provider) => {
            measurements::expire(&mut model.measurements, provider);
        }
        Message::Facts(facts) => model.facts = facts,
        Message::Published(name, fact) => {
            model.published.insert(name, fact);
        }
        Message::StatusPending(provider) => {
            let owner = provider.clone();
            model.refreshing = Some(owner);
            model.status = Status::Pending;
        }
        Message::RestoredUsage(tokens, records) => {
            measurements::restore(&mut model.measurements, tokens, records);
        }
        Message::ProviderChanged => {
            model.provider_revision += 1;
            model.metrics = chat::Metrics::default();
        }
        Message::Status(result) => status(model, result),
        Message::Refresh => {}
        Message::Replay(history, internal) => {
            let mut rows = transcript::replay(history, internal);
            rows.append(&mut model.transcript.rows);
            model.transcript.rows = rows;
        }
        Message::Reset => reset(model),
        Message::Restore(draft) => editor::restore(&mut model.editor, draft),
        Message::Spinner(enabled) => model.spinner_enabled = enabled,
        Message::StopExpired => model.stop_until = None,
        Message::ToolHistory(history) => tool_log::replay(&mut model.transcript.tools.log, history),
        Message::ToolOperations(calls) => tool_log::restore(&mut model.transcript.tools.log, calls),
        Message::ToolNotice(text) => tool_log::notice(&mut model.transcript.tools.log, text),
        Message::User(message) => {
            let text = message.to_owned();
            transcript::user(&mut model.transcript, text, transcript::Delivery::Sent);
        }
    }
    Effect::None
}
