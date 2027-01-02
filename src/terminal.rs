use crate::capabilities::{api, blocks, commands as command_host, layout, render};
use crate::capabilities::{appearance, popup};
use crate::completion::{bindings as rules, menu as completion, prompt};
use crate::terminal_errors as errors;
use crate::{api_keys, credentials};
use crate::{terminal_snapshot, ui_control};
use pank_gleam::contracts::scenario::{Catalog, Preview};
use std::sync::Arc;

use crate::events::{Bus, Notice};
use crate::host::{self, Notices};
use crate::measurements;
use crate::modal;
use crate::modules::{self, Extension};
use crate::orchestration;
use crate::outcome;
use crate::picker;
use crate::session;
use crate::ui;
use crate::watch;
use crate::{
    chat, config,
    context::{self, Conversation},
    hooks, instructions, sessions, tool_log,
};
use crate::{
    editor::{self, Action, Binding},
    extensions::{self, Settings},
    footer,
    herdr::{self, Reporter, State},
    theme,
};
use crate::{handoff, live, statusline};
use crate::{job_view, log_view};
use pank_gleam::contracts::commands::{self, InputDecision, ResolvedTarget};
use pank_gleam::contracts::{
    cache, chat as chat_view,
    context::{self as policy, Decision, Event as Policy, Step as SessionStep},
    interface::{self, Destination, Event as Feedback},
    layout as composition, panel,
};
use pank_gleam::contracts::{editor as bindings, input as entry};

use crossterm::event;
use futures_util::{FutureExt as _, StreamExt as _};
use ratatui::style::Stylize as _;
use std::{
    io::{self, Write as _},
    time::Duration,
};
use tracing::Instrument as _;

const REFRESH: Duration = Duration::from_secs(2);

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Config(#[from] std::env::VarError),
    #[error("Terminal disconnected")]
    Disconnected,
    #[error(transparent)]
    Gleam(#[from] pank_gleam::Error),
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
    Policy(#[from] handoff::Error),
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
    #[error(transparent)]
    Turn(#[from] tokio::task::JoinError),
}

#[derive(Debug)]
enum Request {
    Cards(String, Vec<pank_gleam::contracts::chat::Node>),
    Compact,
    Handoff,
    Message(String),
    Reference(String),
    WorkerNotice,
}

#[derive(Debug)]
enum Submission {
    Command(commands::Invocation),
    Draft(String),
    Fork(ui::Fork),
    Handoff,
    Prepared(Request),
    Session(picker::Selection),
}

enum PendingSubmission {
    Cards(String, Vec<pank_gleam::contracts::chat::Node>),
    Command(commands::Invocation),
    Draft(String),
    Fork(ui::Fork),
    Session(picker::Selection),
}

enum Selection {
    Exit,
    Idle,
    Send(Request),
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
    Deciding(AgentAction),
    Exit,
    Idle,
}

#[derive(Clone, Copy)]
struct PendingStop {
    origin: crate::events::TurnOrigin,
    outcome: crate::events::Outcome,
    waiting_for_workers: bool,
}

pub struct Screen {
    capture: Option<ui_control::Capture>,
    credentials: Option<credentials::Dialog>,
    flow: Flow,
    log: Option<job_view::Viewer>,
    model: ui::Model,
    pending_stop: Option<PendingStop>,
    prompt: Option<crate::events::PromptKind>,
    submissions: std::collections::VecDeque<PendingSubmission>,
    views: Views,
}

type ConversationView =
    live::View<chat_view::ConversationSnapshot, Option<chat_view::ConversationOutput>>;
type MessagesView = live::View<chat_view::MessagesSnapshot, Option<Vec<chat_view::MessageRow>>>;
type ActivityView = live::View<chat_view::Activity, Option<chat_view::ActivityOutput>>;

struct Overlays {
    context: modal::View,
    help: command_host::Help,
    log: live::View<(), Arc<Catalog>>,
    tools: modal::ToolsView,
}

struct Sample {
    catalog: Arc<Catalog>,
    name: String,
    owner: String,
}

struct Scene {
    colors: theme::Palette,
    composition: Vec<PositionedBlock>,
    draft: Draft,
    labels: layout::Labels,
    menu: Vec<ratatui::text::Line<'static>>,
    modifier: ratatui::style::Modifier,
    selectable: ratatui::layout::Rect,
    spacing: theme::Spacing,
}

struct LoadedInstructions {
    generation: extensions::Generation,
    snapshot: instructions::Snapshot,
}

struct Views {
    accepted: composition::Layout,
    activity: ActivityView,
    activity_until: Option<tokio::time::Instant>,
    animation: tokio::time::Interval,
    bindings: prompt::Keys,
    blocks: Vec<(String, appearance::Panel)>,
    bus: Bus,
    cache: live::View<cache::SessionContext, cache::NextContext>,
    colors: theme::Palette,
    commands: command_host::Registry,
    completion: completion::Menu,
    conversation: layout::Cache,
    facts: crate::facts::Subscription,
    handlers: std::path::PathBuf,
    handoff: std::path::PathBuf,
    input_hook: Option<Notification>,
    instructions: std::path::PathBuf,
    instructions_for: Option<extensions::Generation>,
    interface: interface::Interface,
    layout: appearance::Layout,
    layout_error: Option<String>,
    listeners: crate::listeners::registry::View,
    messages: MessagesView,
    mouse: prompt::Mouse,
    notices: Notices,
    overlays: Box<Overlays>,
    pending: Vec<(String, appearance::Panel)>,
    prompt: prompt::Prompt,
    refresh: tokio::time::Interval,
    reporter: Reporter,
    responses: ConversationView,
    root: std::path::PathBuf,
    roster_request: Option<futures_util::future::BoxFuture<'static, String>>,
    sample: Option<Sample>,
    session: pank_gleam::Session,
    settings: Settings,
    status: statusline::View,
    status_context: Option<(reqwest::Client, Option<u16>)>,
    status_request: Option<futures_util::future::BoxFuture<'static, measurements::Response>>,
    stop_hook: Option<Notification>,
    theme: appearance::Theme,
    theme_error: Option<String>,
    visible: Vec<Extension>,
    wording: appearance::Interface,
    wording_error: Option<String>,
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
    if matches!(
        message,
        ui::Message::Agent(session::Event::Update(chat::Update::Finished { .. }))
    ) {
        deliver_previews(screen);
    }
    ui::update(&mut screen.model, message)
}

fn choose(views: &Views) -> Option<Sample> {
    let mut catalogs = vec![
        ("layout".to_owned(), live::scenarios(&views.layout)),
        ("theme".to_owned(), live::scenarios(&views.theme)),
        ("tools".to_owned(), live::scenarios(&views.overlays.tools)),
        ("help".to_owned(), live::scenarios(&views.overlays.help)),
        ("log".to_owned(), live::value(&views.overlays.log)),
        (
            "context".to_owned(),
            live::scenarios(&views.overlays.context),
        ),
    ];
    for (extension, name, catalog) in [
        (
            Extension::Statusline,
            "statusline",
            live::scenarios(&views.status),
        ),
        (
            Extension::Messages,
            "messages",
            live::scenarios(&views.messages),
        ),
        (Extension::Messages, "cache", live::scenarios(&views.cache)),
        (
            Extension::Messages,
            "interface",
            live::scenarios(&views.wording),
        ),
        (
            Extension::Activityline,
            "activityline",
            live::scenarios(&views.activity),
        ),
        (
            Extension::Conversation,
            "conversation",
            live::scenarios(&views.responses),
        ),
        (Extension::Input, "editor", live::scenarios(&views.prompt)),
    ] {
        if is_visible(views, extension) {
            catalogs.push((name.to_owned(), catalog));
        }
    }
    let blocks = views
        .blocks
        .iter()
        .map(|(name, view)| (format!("block.{name}"), live::scenarios(view)));
    catalogs.extend(blocks);
    let catalogs: crate::listeners::debug::Surfaces = catalogs.into_iter().collect();
    let surfaces = catalogs.clone();
    let key = crate::listeners::registry::surfaces(&views.listeners, surfaces)?;
    let (owner, name) = key.strip_prefix("ui.")?.rsplit_once('.')?;
    let (owner, catalog) = catalogs.into_iter().find(|(id, _)| id == owner)?;
    Some(Sample {
        owner,
        name: name.into(),
        catalog,
    })
}

fn selected(views: &Views) -> Option<&Preview> {
    let sample = views.sample.as_ref()?;
    sample.catalog.get(&sample.name)
}

fn show_text(screen: &mut Screen, text: &str) {
    let notice = ui::Message::Feedback(text);
    ui::update(&mut screen.model, notice);
}

fn enqueue(screen: &mut Screen, message: String) {
    let queued = ui::Message::Queue(&message);
    ui::update(&mut screen.model, queued);
    let pending = PendingSubmission::Draft(message);
    screen.submissions.push_back(pending);
}

fn enqueue_command(screen: &mut Screen, invocation: commands::Invocation) {
    let pending = PendingSubmission::Command(invocation);
    screen.submissions.push_back(pending);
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

fn context_source(root: &std::path::Path) -> live::Source {
    const BUNDLED: &str = policy::SOURCE;
    match config::gleam(handoff::FILE) {
        Some(path) => {
            let selected = path.to_owned();
            live::Source::Selected(selected)
        }
        None if config::discover() => {
            let discovered = root.join(handoff::FILE);
            live::Source::Discovered(discovered, BUNDLED)
        }
        None => live::Source::Bundled(BUNDLED),
    }
}

async fn start_conversation(
    session: &pank_gleam::Session,
    root: &std::path::Path,
) -> io::Result<ConversationView> {
    let source = appearance::source(root, Extension::Conversation);
    let mut view = live::start(session, source, &chat_view::CONVERSATION)?;
    live::update(&view, chat_view::ConversationSnapshot { items: Vec::new() });
    live::changed(&mut view).await?;
    Ok(view)
}

async fn start_messages(
    session: &pank_gleam::Session,
    root: &std::path::Path,
) -> io::Result<MessagesView> {
    let source = appearance::source(root, Extension::Messages);
    let mut view = live::start(session, source, &chat_view::MESSAGES)?;
    live::update(
        &view,
        chat_view::MessagesSnapshot {
            feedback: Vec::new(),
            hints: Vec::new(),
            copied: Vec::new(),
            errors: Vec::new(),
            cache: None,
        },
    );
    live::changed(&mut view).await?;
    Ok(view)
}

async fn start_activity(
    session: &pank_gleam::Session,
    root: &std::path::Path,
) -> io::Result<ActivityView> {
    let source = appearance::source(root, Extension::Activityline);
    let mut view = live::start(session, source, &chat_view::ACTIVITY)?;
    let snapshot = Box::new(chat_view::ActivitySnapshot {
        session: chat_view::SessionActivity::Idle,
        pauses: Vec::new(),
        retries: Vec::new(),
        call: None,
        width: 80,
    });
    let activity = chat_view::Activity::Live(snapshot);
    live::update(&view, activity);
    live::changed(&mut view).await?;
    Ok(view)
}

async fn start_tools(
    session: &pank_gleam::Session,
    root: &std::path::Path,
) -> io::Result<modal::ToolsView> {
    let source = appearance::source(root, Extension::ToolView);
    let mut view = live::start(session, source, &chat_view::TOOLS)?;
    live::update(
        &view,
        chat_view::ToolsSnapshot {
            window: Some(0..0),
            mode: chat_view::ToolMode::Main,
            expanded: false,
            width: 80,
            items: Vec::new(),
        },
    );
    live::changed(&mut view).await?;
    Ok(view)
}

async fn start_chat_views(
    session: &pank_gleam::Session,
    root: &std::path::Path,
) -> io::Result<(ActivityView, MessagesView, ConversationView)> {
    tokio::try_join!(
        start_activity(session, root),
        start_messages(session, root),
        start_conversation(session, root),
    )
}

async fn load_overlays(
    session: &pank_gleam::Session,
    directory: &std::path::Path,
) -> io::Result<Box<Overlays>> {
    let source = context_source(directory);
    let context = live::start(session, source, &policy::VIEW)?;
    live::update(
        &context,
        policy::Overlay {
            heading: policy::Heading::Sessions {
                command: String::new(),
                filter: String::new(),
                shown: 0,
                total: 0,
                listing: policy::Listing::Loading,
            },
            width: 80,
            cards: Vec::new(),
        },
    );
    let (help, tools) = tokio::try_join!(
        command_host::start_help(session, directory),
        start_tools(session, directory)
    )?;
    let agent = appearance::source(directory, Extension::Agent);
    let log = live::start(session, agent, &pank_gleam::contracts::tools::LOG)?;
    live::update(&log, ());
    let overlays = Overlays {
        context,
        help,
        log,
        tools,
    };
    let boxed = Box::new(overlays);
    Ok(boxed)
}

async fn prime_prompt(
    prompt: &mut prompt::Prompt,
    model: &ui::Model,
    settings: &extensions::Settings,
    commands: &command_host::Registry,
    colors: &theme::Palette,
) -> io::Result<()> {
    let active = live::value(commands);
    let registry = active.as_deref().map(commands::active_registry);
    let data = prompt::facts(
        model,
        settings,
        registry,
        entry::Menu::Hidden,
        entry::Panel::Closed,
        colors,
    );
    live::update(prompt, data);
    live::changed(prompt).await
}

fn listener_view(execution: &session::Execution) -> crate::listeners::registry::View {
    let registry = session::registry(execution);
    let emitter = crate::jobs::emitter(&registry);
    crate::events::listener_view(emitter)
}

fn publish_initial(model: &ui::Model, settings: &Settings) {
    let provider = extensions::active(settings);
    let facts = crate::facts::snapshot(model, &provider, settings, None);
    api::publish(&facts);
}

fn extension_path(directory: &std::path::Path, extension: Extension) -> std::path::PathBuf {
    let file = modules::file(extension);
    directory.join(file)
}

pub async fn new_screen(
    worker: &std::path::Path,
    extensions: &std::path::Path,
    port: Option<u16>,
) -> io::Result<Screen> {
    let cwd = std::env::current_dir()?;
    let path = |extension| extension_path(extensions, extension);
    crate::runtime::initialize(worker);
    let session = crate::providers::session()?;
    let changes = watch::extensions(extensions).map_err(io::Error::other)?;
    let updates = changes.clone();
    let settings = extensions::connected_settings(extensions, updates).await?;
    let model = ui::init(&cwd);
    publish_initial(&model, &settings);
    let published = extensions::mcp_servers(&settings);
    let servers = Some(published);
    let (bus, notices) = host::start_with_settings(extensions, &changes, port, &session, servers);
    let status = statusline::start(extensions, &session)?;
    let cache_source = context_source(extensions);
    let cache = live::start(&session, cache_source, &cache::VIEW)?;
    live::update(&cache, cache::SessionContext::Unavailable);
    let prompt_state = prompt_input(&model);
    let overlays = load_overlays(&session, extensions);
    let (
        (activity, messages, responses),
        (bindings, mouse, mut prompt),
        (wording, interface),
        commands,
        overlays,
        layout,
        (theme, colors),
    ) = tokio::try_join!(
        start_chat_views(&session, extensions),
        Box::pin(prompt::start(extensions, &session)),
        appearance::interface(&session, extensions, prompt_state),
        command_host::start_registry(&session, extensions),
        Box::pin(overlays),
        appearance::layout(&session, extensions),
        appearance::theme(&session, extensions),
    )?;
    let (accepted, prepared) = initial_layout(&layout)?;
    let visible = visible_blocks(&prepared.blocks);
    let root = extensions.to_owned();
    let source = appearance::source(&root, Extension::Facts);
    let facts = crate::facts::subscribe(&session, source)?;
    if visible.contains(&Extension::Input) {
        prime_prompt(&mut prompt, &model, &settings, &commands, &colors).await?;
    }
    let mut views = Views {
        sample: None,
        accepted,
        layout_error: None,
        listeners: crate::listeners::registry::View::default(),
        pending: Vec::new(),
        root,
        session,
        wording,
        colors,
        wording_error: None,
        theme_error: None,
        facts,
        bus,
        cache,
        notices,
        animation: {
            let period = Duration::from_millis(100);
            let mut timer = tokio::time::interval(period);
            timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            timer
        },
        refresh: tokio::time::interval(REFRESH),
        activity,
        completion: completion::Menu::default(),
        activity_until: None,
        messages,
        blocks: Vec::new(),
        bindings,
        instructions: path(Extension::Instructions),
        interface,
        handlers: path(Extension::Tools),
        handoff: extensions.join(handoff::FILE),
        input_hook: None,
        stop_hook: None,
        commands,
        instructions_for: None,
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
        roster_request: None,
        status_request: None,
        theme,
        visible,
    };
    views.blocks = new_panels(&views, &prepared.blocks)?;
    let screen = make_screen(model, views);
    Ok(screen)
}

fn make_screen(model: ui::Model, views: Views) -> Screen {
    Screen {
        credentials: None,
        capture: None,
        log: None,
        pending_stop: None,
        prompt: None,
        submissions: std::collections::VecDeque::new(),
        model,
        flow: Flow::Idle,
        views,
    }
}

fn selection_changed(screen: &mut Screen) {
    let next = extensions::active(&screen.views.settings);
    if !measurements::selected(&screen.model.measurements, &next) {
        refresh_status(screen);
    }
}

fn refresh_status(screen: &mut Screen) {
    let Some((client, port)) = &screen.views.status_context else {
        return;
    };
    let client = client.clone();
    let provider = extensions::active(&screen.views.settings);
    let request = measurements::refresh(&mut screen.model.measurements, client, *port, provider);
    screen.views.status_request = Some(request);
}

fn replace_quotas(screen: &mut Screen, provider: &str) {
    let expired = ui::Message::QuotasExpired(provider);
    ui::update(&mut screen.model, expired);
    if extensions::active(&screen.views.settings).name == provider {
        refresh_status(screen);
    }
}

fn visible_call(views: &mut Views, model: &ui::Model) -> Option<tool_log::Call> {
    let calls = ui::newest_calls(model);
    let seconds = live::value(&views.activity)?.linger_seconds;
    let linger = Duration::from_secs(seconds);
    let now = std::time::Instant::now();
    let shown = tool_log::shown(calls, linger, now)?;
    views.activity_until = shown.until.map(tokio::time::Instant::from_std);
    Some(shown.call)
}

fn activity_snapshot(views: &mut Views, model: &ui::Model, width: u16) -> chat_view::Activity {
    let width = width.saturating_sub(2);
    if let Some(sample) = &views.sample
        && matches!(selected(views), Some(Preview::Activity(_)))
    {
        return chat_view::Activity::Sample {
            name: sample.name.clone(),
            frame: model.spinner,
            width: usize::from(width),
        };
    }
    let session = if model.state == State::Working {
        chat_view::SessionActivity::Streaming {
            reasoning: model.transcript.reasoning,
            frame: model.spinner_enabled.then_some(model.spinner),
        }
    } else {
        chat_view::SessionActivity::Idle
    };
    let pauses = ui::delays(model)
        .filter_map(|(agent, waiting)| {
            crate::delay::pause(waiting).map(|pause| crate::pause::entry(agent, pause))
        })
        .collect();
    let retries = ui::delays(model)
        .filter_map(|(agent, waiting)| {
            crate::delay::retry(waiting).map(|retry| crate::retry::entry(agent, retry))
        })
        .collect();
    let call = visible_call(views, model).and_then(|visible| tool_log::live_call(&visible));
    let snapshot = Box::new(chat_view::ActivitySnapshot {
        session,
        pauses,
        retries,
        call,
        width: usize::from(width),
    });
    chat_view::Activity::Live(snapshot)
}

fn activity(
    views: &Views,
    colors: &theme::Palette,
    width: u16,
) -> Vec<ratatui::text::Line<'static>> {
    let columns = usize::from(width);
    let output = live::value(&views.activity);
    let Some(output) = output else {
        return Vec::new();
    };
    match render::nodes(&output.rows, colors, columns) {
        Ok(rows) => rows,
        Err(error) => {
            let message = error.to_string();
            vec![ratatui::text::Line::from(message)]
        }
    }
}

fn message_rows(
    rows: &[chat_view::MessageRow],
    colors: &theme::Palette,
) -> Vec<ratatui::text::Line<'static>> {
    rows.iter()
        .map(|row| {
            let padded = format!(" {}", row.text);
            if let Some(style) = theme::named(colors, &row.target) {
                return ratatui::text::Line::styled(padded, style);
            }
            match row.target.parse::<ratatui::style::Color>() {
                Ok(color) => ratatui::text::Line::from(padded).fg(color),
                Err(error) => {
                    let text = format!("Messages error: {}: {error}", row.target);
                    ratatui::text::Line::from(text)
                }
            }
        })
        .collect()
}

fn load_instructions(
    views: &Views,
) -> impl std::future::Future<Output = Result<instructions::Snapshot, Error>> + use<> {
    let profile = extensions::preview_profile(&views.settings);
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
        let prompt = handoff::optional(path, Policy::Instructions).await?;
        if let Some(text) = prompt {
            snapshot.prompt = format!("{text}\n\n{}", snapshot.prompt);
        }
        Ok(snapshot)
    }
}

async fn current_instructions(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    execution: &mut session::Execution,
) -> Result<Option<Result<LoadedInstructions, Error>>, Error> {
    loop {
        if !provider_settled(terminal, events, screen, execution).await?
            || matches!(screen.flow, Flow::Exit)
        {
            return Ok(None);
        }
        let Some(generation) = extensions::generation(&screen.views.settings) else {
            return Ok(None);
        };
        let load = load_instructions(&screen.views);
        let outcome = responsive(terminal, events, screen, execution, load).await?;
        if matches!(screen.flow, Flow::Exit) {
            return Ok(None);
        }
        if extensions::settled_generation(&screen.views.settings) == Some(generation) {
            let current = outcome.map(|snapshot| LoadedInstructions {
                generation,
                snapshot,
            });
            let result = Some(current);
            return Ok(result);
        }
    }
}

async fn failure_notice(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    execution: &mut session::Execution,
    event: Feedback,
) -> Result<String, Error> {
    let handlers = screen.views.handlers.clone();
    let task = feedback(&handlers, event);
    responsive(terminal, events, screen, execution, task).await
}
async fn feedback(handlers: &std::path::Path, event: Feedback) -> String {
    let directory = handlers.parent();
    match crate::handoff::feedback(directory, event).await {
        Ok(value) => value,
        Err(error) => error.to_string(),
    }
}
async fn report_feedback(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    execution: &mut session::Execution,
    event: Feedback,
) -> Result<(), Error> {
    let notice = failure_notice(terminal, events, screen, execution, event).await?;
    show_text(screen, &notice);
    Ok(())
}

async fn instruction_command(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    state: &mut session::Session,
    command: &ResolvedTarget,
) -> Result<bool, Error> {
    let conversation = &mut state.conversation;
    match command {
        ResolvedTarget::Instructions => {
            let notice = instructions::report(&conversation.instructions);
            show_text(screen, &notice);
        }
        ResolvedTarget::Reload => {
            let Some(result) =
                current_instructions(terminal, events, screen, &mut state.execution).await?
            else {
                return Ok(true);
            };
            let event = match result {
                Ok(loaded) => {
                    screen.views.instructions_for = Some(loaded.generation);
                    conversation.instructions = loaded.snapshot;
                    let report = instructions::report(&conversation.instructions);
                    Feedback::Reloaded(report)
                }
                Err(error) => {
                    let detail = error.to_string();
                    Feedback::Reload(detail)
                }
            };
            report_feedback(terminal, events, screen, &mut state.execution, event).await?;
        }
        ResolvedTarget::ApiKeys
        | ResolvedTarget::Cache
        | ResolvedTarget::Context
        | ResolvedTarget::Extension
        | ResolvedTarget::Jobs
        | ResolvedTarget::New
        | ResolvedTarget::Continue
        | ResolvedTarget::Help
        | ResolvedTarget::Notice
        | ResolvedTarget::PeerNotice
        | ResolvedTarget::Editor(_)
        | ResolvedTarget::Model(_)
        | ResolvedTarget::Palette
        | ResolvedTarget::Subagents
        | ResolvedTarget::Sessions
        | ResolvedTarget::Usage => return Ok(false),
    }
    Ok(true)
}

async fn context_command(
    handlers: &std::path::Path,
    settings: &Settings,
    conversation: &Conversation,
    command: &ResolvedTarget,
    metrics: &chat::Metrics,
) -> Option<String> {
    match command {
        ResolvedTarget::Usage => {
            let window = extensions::model_details(settings).context;
            let path = Some(handlers);
            let minimum = extensions::refresh_min_tokens(settings);
            let report = chat::usage_report(conversation, metrics, window, minimum, path).await;
            Some(report)
        }
        ResolvedTarget::Cache => {
            let journal = &conversation.journal;
            let path = Some(handlers);
            let report = chat::cache_report(&journal.requests, journal.restored, path).await;
            Some(report)
        }
        ResolvedTarget::ApiKeys
        | ResolvedTarget::Context
        | ResolvedTarget::Extension
        | ResolvedTarget::Instructions
        | ResolvedTarget::Jobs
        | ResolvedTarget::New
        | ResolvedTarget::Continue
        | ResolvedTarget::Reload
        | ResolvedTarget::Help
        | ResolvedTarget::Notice
        | ResolvedTarget::PeerNotice
        | ResolvedTarget::Editor(_)
        | ResolvedTarget::Model(_)
        | ResolvedTarget::Palette
        | ResolvedTarget::Subagents
        | ResolvedTarget::Sessions => None,
    }
}

fn split_nonempty(text: &str) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    text.split('\n').map(str::to_owned).collect()
}

fn cache_window(
    views: &Views,
    model: &ui::Model,
    provider: &crate::provider::Provider,
) -> Option<chat_view::CacheWindow> {
    if model.state == State::Working {
        return None;
    }
    let details = extensions::model_details(&views.settings);
    let lifetime = details.cache_seconds?;
    let (sent, cached) = measurements::last_request(&model.measurements, provider)?;
    Some(chat_view::CacheWindow {
        provider: provider.name.clone(),
        cached,
        lifetime: u64::from(lifetime),
        sent,
        now: crate::facts::clock()?,
    })
}

fn session_context(
    window: Option<chat_view::CacheWindow>,
    model: &ui::Model,
    settings: &extensions::Settings,
    provider: &crate::provider::Provider,
) -> cache::SessionContext {
    if model.state == State::Working {
        return cache::SessionContext::Unavailable;
    }
    let input = measurements::usage(&model.measurements, provider).and_then(|usage| usage.input);
    let limit = extensions::model_details(settings).context;
    if !config::options().no_session
        && model.history != ui::History::Unsaved
        && let Some(window) = window
    {
        let timing = cache::Timing {
            window,
            received: model.transcript.received,
            input_tokens: input,
            reference_min_tokens: extensions::reference_min_tokens(settings),
        };
        return cache::SessionContext::Active(timing, limit);
    }
    match input {
        Some(tokens) => cache::SessionContext::Budget(tokens, limit),
        None => cache::SessionContext::Unavailable,
    }
}

fn copied_lines(views: &Views, model: &ui::Model) -> Vec<String> {
    match model.copied_until {
        Some(_) => split_nonempty(&views.interface.copied),
        None => Vec::new(),
    }
}

fn visible_errors(errors: &mut errors::Errors, views: &Views) {
    if is_visible(views, Extension::Input) {
        errors::collect(errors, "Input", &views.prompt);
    }
    errors::collect(errors, "context.gleam", &views.overlays.context);
    if is_visible(views, Extension::Statusline) {
        errors::collect(errors, "Statusline", &views.status);
    }
    if is_visible(views, Extension::Activityline) {
        errors::collect(errors, "Activityline", &views.activity);
    }
    if is_visible(views, Extension::Conversation) {
        errors::collect(errors, "Conversation", &views.responses);
    }
    if is_visible(views, Extension::Messages) {
        errors::collect(errors, "Messages", &views.messages);
    }
    for (name, renderer) in views.blocks.iter().chain(&views.pending) {
        if let Some(reason) = live::error(renderer, "Panel") {
            let message = format!("Block error: {name}: {reason}");
            let detail = Some(message);
            errors::add(errors, "Block", detail);
        }
    }
}

fn publish_errors(views: &Views, model: &ui::Model) -> Vec<String> {
    let mut errors = errors::Errors::default();
    errors::collect(&mut errors, "Cache", &views.cache);
    errors::collect(&mut errors, "Commands", &views.commands);
    errors::collect(&mut errors, "Help", &views.overlays.help);
    errors::collect(&mut errors, "Log", &views.overlays.log);
    errors::collect(&mut errors, "Layout", &views.layout);
    let layout_error = views.layout_error.clone();
    errors::add(&mut errors, "Layout", layout_error);
    errors::collect(&mut errors, "Theme", &views.theme);
    errors::collect(&mut errors, "Interface", &views.wording);
    errors::collect(&mut errors, "Tool view", &views.overlays.tools);
    let facts = crate::facts::error(&views.facts);
    errors::add(&mut errors, "Facts", facts);
    let theme_error = views.theme_error.clone();
    errors::add(&mut errors, "Theme", theme_error);
    let wording_error = views.wording_error.clone();
    errors::add(&mut errors, "Interface", wording_error);
    if let Some(reason) = measurements::failure(&model.measurements) {
        let message = format!("Status error: {reason}");
        let detail = Some(message);
        errors::add(&mut errors, "Status", detail);
    }
    if let Some(reason) = extensions::error(&views.settings) {
        let message = format!("Provider error: {reason}");
        let detail = Some(message);
        errors::add(&mut errors, "Provider", detail);
    }
    for message in crate::listeners::registry::errors(&views.listeners) {
        let detail = Some(message);
        errors::add(&mut errors, "Listener", detail);
    }
    errors::collect(&mut errors, "Keybindings", &views.bindings);
    errors::collect(&mut errors, "Mouse", &views.mouse);
    visible_errors(&mut errors, views);
    errors::publish(errors, &views.listeners)
}

fn messages_snapshot(
    views: &Views,
    model: &ui::Model,
    provider: &crate::provider::Provider,
    errors: &[String],
) -> chat_view::MessagesSnapshot {
    let mut hints = Vec::new();
    let feedback = crate::feedback::lines(&model.feedback, &views.interface.refusal_hint);
    if model.exit_until.is_some() {
        let hint = views.interface.exit.clone();
        hints.push(hint);
    }
    if model.stop_until.is_some() && model.stop_workers {
        let active = model.agents;
        if active > 0 {
            let hint = views.interface.interrupt_workers.clone();
            let count = active.to_string();
            let label = hint.replace("%count%", &count);
            hints.push(label);
        }
    }
    if !model.stop_workers && model.stop_until.is_some() && model.processes > 0 {
        let hint = views.interface.interrupt.clone();
        hints.push(hint);
    }
    if model.native_mouse {
        let hint = views.interface.selection.clone();
        hints.push(hint);
    }
    if model.cancelled_until.is_some() {
        let hint = views.interface.cancelled.trim().to_owned();
        hints.push(hint);
    }
    let copied = copied_lines(views, model);
    let cache = cache_window(views, model, provider);
    if let Some(Preview::Interface(data)) = selected(views) {
        let prompt = data.prompt.clone();
        hints.push(prompt);
    }
    let hints = hints.join(" | ");
    let errors = errors.join(" | ");
    chat_view::MessagesSnapshot {
        feedback,
        hints: split_nonempty(&hints),
        copied,
        errors: split_nonempty(&errors),
        cache,
    }
}

fn system_line(views: &Views, colors: &theme::Palette) -> Vec<ratatui::text::Line<'static>> {
    if let Some(Preview::Messages(rows)) = selected(views) {
        return message_rows(rows, colors);
    }
    let Some(mut rows) = live::value(&views.messages) else {
        return Vec::new();
    };
    let notice = match selected(views) {
        Some(Preview::Cache(notice)) => notice.clone(),
        _ => live::value(&views.cache),
    };
    match notice {
        cache::NextContext::Continue => {}
        cache::NextContext::Reference(row) | cache::NextContext::Compact(row) => rows.push(row),
    }
    message_rows(&rows, colors)
}

fn selection_style(views: &Views) -> Result<ratatui::style::Modifier, Error> {
    let name = views.interface.selection_style.clone();
    let modifier = crate::selection::style(&name)?;
    Ok(modifier)
}

fn delivery_labels(views: &Views) -> Result<layout::Labels, Error> {
    let name = views.interface.error_color.clone();
    let error = name.parse().map_err(io::Error::other)?;
    let pending = views.interface.pending.clone();
    let labels = layout::Labels {
        error,
        failed: views.interface.failed.clone(),
        refusal_hint: views.interface.refusal_hint.clone(),
        pending: pending
            .iter()
            .map(|role| render::role(role))
            .collect::<Result<_, _>>()?,
    };
    Ok(labels)
}

fn draft(
    views: &Views,
    model: &ui::Model,
    area: ratatui::layout::Size,
    spacing: &theme::Spacing,
    colors: &theme::Palette,
) -> Result<Draft, Error> {
    let live_prompt = live::value(&views.prompt);
    let mut isolated = editor::Editor::default();
    let (prompt, draft) = match selected(views) {
        Some(Preview::Input(lines, view)) => {
            let text = lines.join("\n");
            editor::insert(&mut isolated, &text);
            (view.as_ref(), &isolated)
        }
        _ => (live_prompt.as_ref(), &model.editor),
    };
    let prefix = if is_visible(views, Extension::Input) {
        prompt.prefix.clone()
    } else {
        String::new()
    };
    let boxed = area.height >= 4 && area.width >= 4;
    let border = if boxed { 2 } else { 0 };
    let available = area.width.saturating_sub(border);
    let maximum = available.saturating_sub(1).midpoint(0);
    let padding = if boxed { spacing.input.min(maximum) } else { 0 };
    let width = usize::from(available - padding * 2);
    let geometry = editor::geometry(prefix, width);
    let (content, caret, column) = editor::layout(draft, &geometry);
    let rows = content.split('\n').count().max(caret + 1);
    let total = u16::try_from(rows)?;
    let cursor_x = u16::try_from(column)? + u16::from(boxed) + padding;
    let limit = area.height.midpoint(0).max(border + 1);
    let height = total.saturating_add(border).min(limit);
    let editor_offset = u16::try_from(caret + 1)?.saturating_sub(height - border);
    let cursor_y = u16::try_from(caret)? - editor_offset + u16::from(boxed);
    let frame_border = if boxed {
        let style = match selected(views) {
            Some(Preview::Interface(data)) => data.border.clone(),
            _ => views.interface.border.clone(),
        };
        let kind = style.parse().map_err(io::Error::other)?;
        Some((padding, kind))
    } else {
        None
    };
    let working = if boxed && is_visible(views, Extension::Input) {
        let line = prompt::line(&prompt.working, colors)?;
        Some(line)
    } else {
        None
    };
    let highlighted = model.transcript.scroll.reading || model.fork.is_some();
    let widget = layout::prompt(content, editor_offset, frame_border, highlighted, colors);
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
    views: &Views,
    component: blocks::Component,
    name: &str,
    (colors, width): (&theme::Palette, u16),
) -> Result<Content, Error> {
    let content = match component {
        blocks::Component::Input => Content::Input,
        blocks::Component::Statusline => {
            let rows = match selected(views) {
                Some(Preview::Status(rows)) => rows.clone(),
                _ => live::value(&views.status),
            };
            let columns = width.saturating_sub(2);
            let text = footer::styled(rows, colors, columns);
            text_content(text, 1)
        }
        blocks::Component::Messages => {
            let rows = system_line(views, colors);
            let body = layout::wrapped(rows);
            let widget = Box::new(body);
            Content::Messages(widget)
        }
        blocks::Component::Activityline => {
            let inset = 1;
            let columns = width.saturating_sub(inset * 2);
            let rows = activity(views, colors, columns);
            let body = layout::clipped(rows);
            let widget = Box::new(body);
            Content::Text { inset, widget }
        }
        blocks::Component::Custom => {
            let (_, renderer) = views
                .blocks
                .iter()
                .find(|(loaded, _)| loaded == name)
                .ok_or_else(|| io::Error::other("Missing custom block"))?;
            let output = match selected(views) {
                Some(Preview::Panel(rows))
                    if views.sample.as_ref().is_some_and(|sample| {
                        sample.owner.strip_prefix("block.") == Some(name)
                    }) =>
                {
                    let panel = rows.clone();
                    Some(panel)
                }
                _ => live::value(renderer),
            };
            let rows = appearance::rows(output, colors);
            text_content(rows, 0)
        }
    };
    Ok(content)
}

fn prepare_block(
    views: &Views,
    area: ratatui::layout::Size,
    draft: &Draft,
    colors: &theme::Palette,
    spec: blocks::Block,
) -> Result<PreparedBlock, Error> {
    let content = match spec.body {
        blocks::Body::Conversation => Content::Conversation,
        blocks::Body::Sized(component, _) => {
            component_content(views, component, &spec.name, (colors, area.width))?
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
    views: &Views,
    area: ratatui::layout::Size,
    draft: &Draft,
    colors: &theme::Palette,
    specs: Vec<blocks::Block>,
) -> Result<Vec<PreparedBlock>, Error> {
    specs
        .into_iter()
        .filter(|block| block.visible)
        .map(|spec| prepare_block(views, area, draft, colors, spec))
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

fn initial_layout(
    layout: &appearance::Layout,
) -> io::Result<(composition::Layout, extensions::Layout)> {
    let accepted = appearance::spec(layout)?;
    let initial = accepted.clone();
    let prepared = appearance::prepare(initial);
    Ok((accepted, prepared))
}

fn new_panels(
    views: &Views,
    specs: &[blocks::Block],
) -> io::Result<Vec<(String, appearance::Panel)>> {
    let mut additions = Vec::new();
    for spec in specs
        .iter()
        .filter(|block| block.visible && block_extension(block) == Extension::Block)
    {
        if views
            .blocks
            .iter()
            .chain(&views.pending)
            .any(|(name, _)| *name == spec.name)
        {
            continue;
        }
        let renderer = appearance::panel(&views.session, &views.root, &spec.name)?;
        let name = spec.name.clone();
        additions.push((name, renderer));
    }
    Ok(additions)
}

fn prepare_layout(views: &mut Views) -> io::Result<extensions::Layout> {
    views.activity_until = None;
    let candidate = appearance::spec(&views.layout)?;
    let next = candidate.clone();
    let prepared = appearance::prepare(next);
    let visible = |(name, _): &(String, appearance::Panel)| {
        prepared
            .blocks
            .iter()
            .any(|block| block.visible && block.name == *name)
    };
    views.pending.retain(visible);
    match new_panels(views, &prepared.blocks) {
        Ok(additions) => {
            views.layout_error = None;
            views.pending.extend(additions);
        }
        Err(error) => {
            views.layout_error = Some(format!("Layout error: {error}"));
            let active = views.accepted.clone();
            let retained = appearance::prepare(active);
            return Ok(retained);
        }
    }
    if views.pending.iter().any(|(_, panel)| !live::ready(panel)) {
        let active = views.accepted.clone();
        let retained = appearance::prepare(active);
        return Ok(retained);
    }
    views.blocks.retain(visible);
    views.blocks.append(&mut views.pending);
    views.visible = visible_blocks(&prepared.blocks);
    views.accepted = candidate;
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
    interface: &interface::Interface,
    colors: &theme::Palette,
) {
    let notice = interface.loading.clone();
    let line = ratatui::text::Line::from(notice).fg(colors.accent);
    layout::paragraph(frame, region, line);
}

fn paint_captions(
    frame: &mut ratatui::Frame<'_>,
    region: ratatui::layout::Rect,
    working: ratatui::text::Line<'static>,
    (model, scroll): (&ui::Model, &crate::transcript::Scroll),
    (prompt, colors): (&prompt::Prompt, &theme::Palette),
) -> Result<Option<ratatui::layout::Rect>, Error> {
    let border = layout::border_row(region);
    let transcript = &model.transcript;
    if scroll.reading || model.fork.is_some() {
        let snapshot = live::value(prompt);
        let label = prompt::scroll(&snapshot, colors, layout::caption_room(border))?;
        if let Some(right) = layout::right_caption(frame, border, label)? {
            let width = right.x.saturating_sub(border.x + 1);
            let left = ratatui::layout::Rect { width, ..border };
            layout::left_caption(frame, left, working)?;
        }
        return Ok(None);
    }
    let free = layout::left_caption(frame, border, working)?;
    let Some(_) = crate::transcript::unseen(transcript, scroll) else {
        return Ok(None);
    };
    let room = layout::caption_room(free);
    let snapshot = live::value(prompt);
    let label = prompt::scroll(&snapshot, colors, room)?;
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

fn modal_renderers(views: &Views) -> modal::Renderers<'_> {
    modal::Renderers {
        context: &views.overlays.context,
        help: live::value(&views.overlays.help),
        worker_limit: views.interface.worker_limit,
        tools: &views.overlays.tools,
    }
}

fn completion_menu(
    views: &mut Views,
    model: &ui::Model,
    loading: bool,
    colors: &theme::Palette,
    keys: Option<&credentials::Dialog>,
) -> io::Result<Vec<ratatui::text::Line<'static>>> {
    if !is_visible(views, Extension::Input) {
        views.completion = completion::Menu::default();
        let empty = Vec::new();
        return Ok(empty);
    }
    if let Some(Preview::Input(_, view)) = selected(views) {
        return prompt::rows(&view.menu, colors);
    }
    let view = live::value(&views.prompt);
    let active = live::value(&views.commands);
    let registry = active.as_deref().map(commands::active_registry);
    let menu = if loading
        || model.transcript.scroll.reading
        || model.fork.is_some()
        || keys.is_some()
        || (model.palette.is_none() && modal::open(&model.transcript.tools))
    {
        views.completion = completion::Menu::default();
        entry::Menu::Hidden
    } else if let Some(palette) = &model.palette {
        prompt::palette(palette)
    } else {
        let current = active.as_ref();
        completion::update(
            &mut views.completion,
            &view.file_marker,
            current,
            &model.editor,
        );
        completion::visible(&views.completion)
    };
    let visible = !matches!(menu, entry::Menu::Hidden);
    let facts = prompt::facts(
        model,
        &views.settings,
        registry,
        menu,
        match keys {
            Some(dialog) => credentials::panel(dialog)?,
            None => entry::Panel::Closed,
        },
        colors,
    );
    let private = keys.is_some() || private_draft(model);
    live::update_sensitive(&views.prompt, facts, private);
    if visible {
        prompt::rows(&view.menu, colors)
    } else {
        let lines = Vec::new();
        Ok(lines)
    }
}

fn update_views(
    views: &mut Views,
    model: &ui::Model,
    area: ratatui::layout::Size,
) -> io::Result<extensions::Layout> {
    let provider = extensions::active(&views.settings);
    let dimensions = Some(area);
    let facts = crate::facts::snapshot(model, &provider, &views.settings, dimensions);
    api::publish(&facts);
    let size = composition::Size {
        width: area.width,
        height: area.height,
    };
    let viewport = composition::Viewport::Resized(size);
    live::update(&views.layout, viewport);
    let prompt = prompt_input(model);
    live::update(&views.wording, prompt);
    let prepared = prepare_layout(views)?;
    if (!views.blocks.is_empty() || !views.pending.is_empty())
        && area.width > 0
        && extensions::generation(&views.settings).is_some()
    {
        let status = statusline::snapshot(model, &views.settings, &provider, area.width)?;
        let published = crate::listeners::registry::values(&views.listeners);
        for (_, panel) in views.blocks.iter().chain(&views.pending) {
            live::update(
                panel,
                panel::Snapshot {
                    status: status.clone(),
                    height: area.height,
                    facts: model.facts.clone(),
                    published: published.clone(),
                },
            );
        }
    }
    if is_visible(views, Extension::Statusline) {
        statusline::update(
            &views.status,
            &views.listeners,
            model,
            &views.settings,
            &provider,
            area.width,
        )?;
    }
    let input = measurements::usage(&model.measurements, &provider).and_then(|usage| usage.input);
    let window = extensions::model_details(&views.settings).context;
    modal::update(
        &views.overlays.context,
        &model.transcript.tools,
        input,
        window,
        area.width,
    )?;
    if is_visible(views, Extension::Conversation) {
        let show_age = !is_visible(views, Extension::Messages)
            || !matches!(live::value(&views.cache), cache::NextContext::Reference(_));
        let snapshot =
            layout::conversation_snapshot(&model.transcript, area, &prepared.spacing, show_age);
        live::update(&views.responses, snapshot);
    }
    let errors = publish_errors(views, model);
    if is_visible(views, Extension::Messages) {
        let snapshot = messages_snapshot(views, model, &provider, &errors);
        let cache_window = snapshot.cache.clone();
        let timing = session_context(cache_window, model, &views.settings, &provider);
        live::update(&views.cache, timing);
        live::update(&views.messages, snapshot);
    }
    if is_visible(views, Extension::Activityline) {
        let snapshot = activity_snapshot(views, model, area.width);
        live::update(&views.activity, snapshot);
    }
    let limit = popup::size(model.transcript.tools.popup, popup::Size::Wide);
    let modal_width = popup::width(area.width, limit);
    let tools_data = modal::tools_snapshot(
        &model.transcript.tools,
        modal_width,
        area.height,
        views.interface.worker_limit,
    );
    live::update(&views.overlays.tools, tools_data);
    Ok(prepared)
}
fn prepare_scene(
    views: &mut Views,
    model: &ui::Model,
    area: ratatui::layout::Size,
    loading: bool,
    prepared: extensions::Layout,
    keys: Option<&credentials::Dialog>,
) -> Result<Scene, Error> {
    let (area, prepared) = match selected(views) {
        Some(Preview::Layout(size, layout)) => {
            let viewport = ratatui::layout::Size {
                width: area.width.min(size.width),
                height: area.height.min(size.height),
            };
            let layout = layout.clone();
            (viewport, appearance::prepare(layout))
        }
        _ => (area, prepared),
    };
    let spacing = prepared.spacing;
    let colors = match selected(views) {
        Some(Preview::Theme(data)) => theme::parse(data).map_err(io::Error::other)?,
        _ => views.colors.clone(),
    };
    let draft = draft(views, model, area, &spacing, &colors)?;
    let menu = completion_menu(views, model, loading, &colors, keys)?;
    let blocks = prepare_blocks(views, area, &draft, &colors, prepared.blocks)?;
    let composition = position_blocks(area, blocks);
    let selectable = selection_area(&composition);
    let modifier = selection_style(views)?;
    let labels = delivery_labels(views)?;

    Ok(Scene {
        colors,
        composition,
        draft,
        labels,
        menu,
        modifier,
        selectable,
        spacing,
    })
}

fn paint_blocks(
    frame: &mut ratatui::Frame<'_>,
    views: &mut Views,
    scene: &mut Scene,
    (loading, sample): (bool, Option<&Preview>),
    transcript: &crate::transcript::Transcript,
    scroll: &mut crate::transcript::Scroll,
    messages: &mut crate::feedback::Viewport,
) -> Option<ratatui::layout::Rect> {
    let mut border = None;
    for block in std::mem::take(&mut scene.composition) {
        let region = block.region;
        if region.height == 0 {
            continue;
        }
        match block.content {
            Content::Conversation => {
                if loading {
                    paint_loading(frame, region, &views.interface, &scene.colors);
                } else {
                    let live_output = live::value(&views.responses);
                    let rendered = live_output.as_ref();
                    layout::render(
                        frame,
                        region,
                        transcript,
                        scroll,
                        &scene.colors,
                        (rendered, &mut views.conversation, &scene.labels),
                        &scene.spacing,
                    );
                }
            }
            Content::Input => {
                let focused = !transcript.scroll.reading
                    && !modal::open(&transcript.tools)
                    && !matches!(
                        sample,
                        Some(
                            Preview::Context(_)
                                | Preview::Tools(_)
                                | Preview::Help(_)
                                | Preview::Input(..)
                        )
                    );
                paint_input(frame, region, &scene.draft, focused);
                border = Some(region);
            }
            Content::Messages(widget) => {
                let overflow = views.interface.overflow.clone();
                *messages = layout::messages(
                    frame,
                    region,
                    (*widget, block.height),
                    messages.offset,
                    &overflow,
                    &scene.colors,
                );
            }
            Content::Text { inset, widget } => {
                paint_text(frame, region, inset, *widget);
            }
        }
    }

    border
}

fn dialog_focus(
    keys: Option<&credentials::Dialog>,
    model: &ui::Model,
) -> Option<(popup::State, bool)> {
    if let Some(dialog) = keys {
        let state = credentials::state(dialog);
        return Some((state, false));
    }
    let palette = model.palette.as_ref()?;
    Some((palette.popup, true))
}

fn private_draft(model: &ui::Model) -> bool {
    let palette = model
        .palette
        .as_ref()
        .is_some_and(|menu| !editor::draft(&menu.query).is_empty());
    let search = modal::searching(&model.transcript.tools);
    palette || search || !editor::draft(&model.editor).is_empty()
}

fn paint_dialog(
    frame: &mut ratatui::Frame<'_>,
    views: &Views,
    colors: &theme::Palette,
    model: &ui::Model,
    keys: Option<&credentials::Dialog>,
    jobs: Option<&job_view::Viewer>,
) -> Option<ratatui::layout::Rect> {
    if let Some((state, searchable)) = dialog_focus(keys, model) {
        let private = keys.is_some() || private_draft(model);
        let prompt = live::dialog(&views.prompt, private)?;
        return prompt::input_dialog(frame, &prompt.dialog, colors, state, searchable);
    }
    jobs.map(|view| job_view::render(frame, view, colors))
}

fn snapshot(
    screen: &mut Screen,
    buffer: &ratatui::buffer::Buffer,
    popup_area: Option<ratatui::layout::Rect>,
) {
    let Some(request) = screen.capture.take() else {
        return;
    };
    let result = if selected(&screen.views).is_some() {
        let reason = "Clear the debug_ui preview first".to_owned();
        Err(reason)
    } else if screen.credentials.is_some() {
        let reason = "Credential dialog is private".to_owned();
        Err(reason)
    } else if private_draft(&screen.model) {
        let reason = "Unsent drafts are private".to_owned();
        Err(reason)
    } else {
        terminal_snapshot::render(&request, buffer, popup_area)
    };
    respond(request.reply, result);
}

fn view(
    terminal: &mut ratatui::Terminal<impl ratatui::backend::Backend<Error: Send + Sync + 'static>>,
    screen: &mut Screen,
    loading: bool,
) -> Result<ui::Message<'static>, Error> {
    let views = &mut screen.views;
    let model = &screen.model;
    let keys = screen.credentials.as_ref();
    let jobs = screen.log.as_ref();
    let area = terminal.size().map_err(io::Error::other)?;
    views.sample = choose(views);
    let prepared = update_views(views, model, area)?;
    let mut scene = prepare_scene(views, model, area, loading, prepared, keys)?;
    let selection = views.sample.take();
    let sample = selection
        .as_ref()
        .and_then(|sample| sample.catalog.get(&sample.name));
    let transcript = &model.transcript;
    let mut scroll = transcript.scroll;
    let mut tools = modal::placement(&model.transcript.tools);
    let mut surface = Ok(None);
    let mut scroll_label = Ok(None);
    let mut messages = crate::feedback::Viewport::default();
    if sample.is_none() {
        messages.offset = crate::feedback::offset(&model.feedback);
    }
    let mut popup_area = None;
    let completed = terminal
        .draw(|frame| {
            if let Some(Preview::Log { heading, text }) = sample {
                let state = popup::State::default();
                log_view::paint(frame, heading, text, None, &scene.colors, state);
                return;
            }
            let border = paint_blocks(
                frame,
                views,
                &mut scene,
                (loading, sample),
                transcript,
                &mut scroll,
                &mut messages,
            );
            let capture = |target: &mut ratatui::Frame<'_>, body| {
                crate::selection::capture(target, body, &model.selection, scene.modifier, loading)
            };
            if !modal::open(&transcript.tools) {
                surface = capture(frame, scene.selectable);
            }
            if let (Some(region), Some(line)) = (border, scene.draft.working.clone()) {
                let drawing = (&views.prompt, &scene.colors);
                let reading = (&*model, &scroll);
                scroll_label = paint_captions(frame, region, line, reading, drawing);
            }
            let menu = std::mem::take(&mut scene.menu);
            layout::completion(frame, border, menu);
            layout::hyperlinks(frame, &mut views.conversation);
            if keys.is_some() || model.palette.is_some() || jobs.is_some() {
                popup_area = paint_dialog(frame, views, &scene.colors, model, keys, jobs);
                return;
            }
            if !loading {
                let renderers = modal_renderers(views);
                if let Some(Preview::Input(_, view)) = sample
                    && !view.dialog.cards.is_empty()
                {
                    let state = popup::State::default();
                    prompt::input_dialog(frame, &view.dialog, &scene.colors, state, false);
                } else {
                    tools = modal::render(
                        frame,
                        &model.transcript.tools,
                        &scene.colors,
                        &renderers,
                        sample,
                    );
                    if modal::open(&transcript.tools) {
                        popup_area = tools.outer;
                        surface = capture(frame, tools.body);
                    }
                }
            }
        })
        .map_err(io::Error::other)?;
    let arrangement = ui::Arrangement {
        editor: scene.draft.geometry,
        messages,
        scroll,
        scroll_label: scroll_label?,
        surface: surface?,
        tools,
    };
    let preview = sample.is_some();
    views.sample = selection;
    snapshot(screen, completed.buffer, popup_area);
    if preview {
        return Ok(ui::Message::Refresh);
    }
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
            if let Some(view)=&mut screen.log {job_view::refresh(view).await;}
            return Ok(ui::Message::Refresh);
        }
        message = background(screen, execution, turn) => return message,
    };
    let event = next.ok_or(Error::Disconnected)??;
    if let Some(dialog) = &mut screen.credentials {
        let bindings = live::value(&screen.views.bindings);
        if credentials::handle(dialog, &bindings, event) {
            screen.credentials = None;
        }
        return Ok(ui::Message::Refresh);
    }
    if let Some(view) = &mut screen.log {
        let bindings = live::value(&screen.views.bindings);
        if job_view::handle(view, event, &bindings).await {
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
    let cancelled = after(model.cancelled_until);
    let copied = after(model.copied_until);
    let stop = after(model.stop_until);
    let next = ui::next_countdown(model);
    let countdown = after(next);
    async move {
        tokio::select! {
            () = activity => ui::Message::Refresh,
            () = exit => ui::Message::ExitExpired,
            () = cancelled => ui::Message::CancellationExpired,
            () = copied => ui::Message::CopyExpired,
            () = stop => ui::Message::StopExpired,
            () = countdown => ui::Message::Refresh,
        }
    }
}

fn settings_refreshed(screen: &mut Screen) {
    if extensions::error(&screen.views.settings).is_some()
        || extensions::role(&screen.views.settings).is_some()
    {
        return;
    }
    selection_changed(screen);
}

async fn requested<T>(request: Option<&mut futures_util::future::BoxFuture<'static, T>>) -> T {
    match request {
        Some(task) => task.await,
        None => std::future::pending().await,
    }
}

async fn overlays_changed(
    overlays: &mut Overlays,
    keys: &mut Option<credentials::Dialog>,
) -> io::Result<()> {
    tokio::select! {
        result = live::changed(&mut overlays.help) => result?,
        result = live::changed(&mut overlays.log) => result?,
        () = credentials::settle(keys) => {},
        result = live::changed(&mut overlays.context) => if let Err(error)=result {tracing::error!(%error);},
        result = live::changed(&mut overlays.tools) => {
            if let Err(error) = result {
                tracing::warn!(%error);
            }
        },
    }
    Ok(())
}

fn apply_labels(views: &mut Views) {
    match appearance::labels(&views.wording) {
        Ok(data) => {
            views.interface = data;
            views.wording_error = None;
        }
        Err(error) => views.wording_error = Some(format!("Interface error: {error}")),
    }
}
fn apply_colors(views: &mut Views) {
    match appearance::colors(&views.theme) {
        Ok(data) => {
            views.colors = data;
            views.theme_error = None;
        }
        Err(error) => views.theme_error = Some(format!("Theme error: {error}")),
    }
}
fn settings_event(
    screen: &mut Screen,
    execution: &session::Execution,
    event: extensions::SettingsEvent,
) -> ui::Message<'static> {
    match event {
        extensions::SettingsEvent::Reloaded => settings_refreshed(screen),
        extensions::SettingsEvent::Selected { previous, notice } => {
            let provider = extensions::active(&screen.views.settings);
            if previous != provider {
                let context = extensions::model_details(&screen.views.settings).context;
                session::select_model(execution, &previous, &provider, context);
                selection_changed(screen);
            }
            if let Some(text) = notice {
                show_text(screen, &text);
            }
            return ui::Message::Refresh;
        }
        extensions::SettingsEvent::Failed(error) => {
            let reason = error.to_string();
            show_text(screen, &reason);
            return ui::Message::Refresh;
        }
    }
    let enabled = extensions::spinner_enabled(&screen.views.settings);
    ui::Message::Spinner(enabled)
}

async fn chat_views_changed(
    cache: &mut live::View<cache::SessionContext, cache::NextContext>,
    (messages, activity, responses): (&mut MessagesView, &mut ActivityView, &mut ConversationView),
    (show_messages, show_activity, show_conversation): (bool, bool, bool),
) -> io::Result<()> {
    tokio::select! {
        result = live::changed(cache), if show_messages => result,
        result = live::changed(messages), if show_messages => result,
        result = live::changed(activity), if show_activity => result,
        result = live::changed(responses), if show_conversation => result,
    }
}

fn animating(screen: &Screen, working: bool) -> bool {
    (working && screen.model.spinner_enabled)
        || matches!(selected(&screen.views), Some(Preview::Activity(_)))
}

async fn account_status(
    request: Option<&mut futures_util::future::BoxFuture<'static, measurements::Response>>,
    deadline: Option<tokio::time::Instant>,
) -> Option<measurements::Response> {
    tokio::select! {
        () = after(deadline) => None,
        result = requested(request) => Some(result),
    }
}

fn status_event(
    screen: &mut Screen,
    result: Option<measurements::Response>,
) -> ui::Message<'static> {
    if let Some(response) = result {
        screen.views.status_request = None;
        return ui::Message::Status(response);
    }
    refresh_status(screen);
    ui::Message::Refresh
}

async fn background(
    screen: &mut Screen,
    execution: &mut session::Execution,
    turn: Option<&mut session::Turn<'_>>,
) -> Result<ui::Message<'static>, Error> {
    let active = turn.is_some();
    let animate = animating(screen, active);
    let expiration = expiry(screen);
    let expired = Box::pin(expiration);
    let refresh = ui::Message::Refresh;
    let registry = session::registry(execution);
    let reserve = crate::jobs::reserve(&registry);
    let activity = hooks::activity(reserve);
    let show_chat = (
        is_visible(&screen.views, Extension::Messages),
        is_visible(&screen.views, Extension::Activityline),
        is_visible(&screen.views, Extension::Conversation),
    );
    tokio::select! {
        notice = hook_update(activity, screen.model.hook, &mut screen.views.input_hook, &mut screen.views.stop_hook) => {
            hook_feedback(screen, notice);
            Ok(refresh)
        },
        message = expired => Ok(message),
        _tick = screen.views.animation.tick(), if animate => Ok(ui::Message::Animate),
        result = session::poll(turn, execution) => {
            let event = ui::Message::Agent(result?);
            Ok(event)
        },
        result=crate::facts::changed(&mut screen.views.facts,&mut screen.views.listeners)=>{let message=result?.map_or(refresh,ui::Message::Facts);Ok(message)}
        event = extensions::settings_changed(&mut screen.views.settings) => Ok(settings_event(screen, execution, event)),
        text = requested(screen.views.roster_request.as_mut()) => {
            screen.views.roster_request = None;
            show_text(screen, &text);
            Ok(refresh)
        },
        result = account_status(screen.views.status_request.as_mut(), measurements::next_poll(&screen.model.measurements)) => Ok(status_event(screen, result)),
        _tick = screen.views.refresh.tick() => {
            Ok(refresh)
        },
        Some(notice) = screen.views.notices.recv() => {
            report_notice(screen, notice);
            Ok(refresh)
        },
        result = chat_views_changed(
            &mut screen.views.cache,
            (
                &mut screen.views.messages,
                &mut screen.views.activity,
                &mut screen.views.responses,
            ),
            show_chat,
        ), if show_chat != (false, false, false) => {
            result?;
            Ok(refresh)
        },
        result = appearance::changed_blocks(&mut screen.views.pending) => {
            result?;
            Ok(refresh)
        },
        result = appearance::changed_blocks(&mut screen.views.blocks) => {
            result?;
            Ok(refresh)
        },
        result = live::changed(&mut screen.views.commands) => {result?; Ok(refresh)},
        result=prompt::bindings_changed(&mut screen.views.bindings, &mut screen.views.mouse)=>{result?;Ok(refresh)},
        result=live::changed(&mut screen.views.wording)=>{result?;apply_labels(&mut screen.views);Ok(refresh)},
        result=live::changed(&mut screen.views.theme)=>{result?;apply_colors(&mut screen.views);Ok(refresh)},
        result=live::changed(&mut screen.views.layout)=>{result?;Ok(refresh)},
        result = overlays_changed(&mut screen.views.overlays, &mut screen.credentials) => {result?; Ok(refresh)},
        result = live::changed(&mut screen.views.status), if is_visible(&screen.views, Extension::Statusline) => {
            result?;
            Ok(refresh)
        },
        () = completion::changed(&mut screen.views.completion) => Ok(refresh),
        result=live::changed(&mut screen.views.prompt)=>{result?;Ok(refresh)},
    }
}

fn prompt_input(model: &ui::Model) -> interface::Prompt {
    let now = tokio::time::Instant::now();
    interface::Prompt {
        mode: input_mode(model).into(),
        armed: armed_action(model, now).into(),
        working: ui::reported(model) == State::Working,
    }
}
fn input_mode(model: &ui::Model) -> &'static str {
    if let Some(palette) = &model.palette {
        return if popup::list(palette.popup) {
            "palette-list"
        } else {
            "palette"
        };
    }
    if !modal::open(&model.transcript.tools) {
        return ui::draft_mode(model);
    }
    modal::input_mode(&model.transcript.tools)
}

fn armed_action(model: &ui::Model, now: tokio::time::Instant) -> &'static str {
    if model.top_armed {
        return "top";
    }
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

fn key_event<'input>(
    model: &'input ui::Model,
    key: event::KeyEvent,
    name: &'input str,
    now: tokio::time::Instant,
) -> rules::Event<'input> {
    rules::Event {
        name,
        mode: input_mode(model),
        modifiers: key.modifiers,
        character: matches!(key.code, event::KeyCode::Char(_)),
        phase: ui::phase(model),
        draft: editor::draft(&model.editor),
        armed: armed_action(model, now),
    }
}

fn key_message(screen: &mut Screen, key: event::KeyEvent) -> ui::Message<'static> {
    let name = if let event::KeyCode::Char(ch) = key.code {
        ch.to_string()
    } else {
        format!("{:?}", key.code)
    };
    let now = tokio::time::Instant::now();
    let bindings = live::value(&screen.views.bindings);
    let before = key_event(&screen.model, key, &name, now);
    let completion = rules::action(&before, &bindings.completion);
    if screen.model.palette.is_none()
        && !modal::open(&screen.model.transcript.tools)
        && !screen.model.transcript.scroll.reading
        && screen.model.fork.is_none()
        && completion::key(
            &mut screen.views.completion,
            completion,
            &mut screen.model.editor,
        )
    {
        return ui::Message::Refresh;
    }
    let input = key_event(&screen.model, key, &name, now);
    let Some(shortcut) = rules::action(&input, &bindings.keys) else {
        return ui::Message::Refresh;
    };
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
        return ui::Message::Refresh;
    }
    if let Some(palette) = &screen.model.palette
        && matches!(
            shortcut,
            editor::Shortcut::Key {
                binding: Binding::Submit,
                ..
            }
        )
    {
        let view = live::value(&screen.views.prompt);
        let active = live::value(&screen.views.commands);
        let registry = active.as_deref().map(commands::active_registry);
        let chosen = match prompt::choose(&view, palette, &screen.views.settings, registry) {
            Some(prompt::Choice::Invoke(invocation)) => {
                return ui::Message::PaletteCommand(invocation);
            }
            Some(prompt::Choice::Shortcut(selected)) => selected,
            None => return ui::Message::Refresh,
        };
        let pressed = ui::Key {
            name,
            now,
            shortcut: chosen,
        };
        let message = ui::Message::PaletteChosen(pressed);
        return message;
    }
    let pressed = ui::Key {
        name,
        now,
        shortcut,
    };
    ui::Message::Key(pressed)
}

async fn execute_notice(
    screen: &mut Screen,
    invocation: &commands::Invocation,
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    execution: &mut session::Execution,
) -> Result<String, Error> {
    let Some(active) = live::value(&screen.views.commands) else {
        let notice = "Commands unavailable".to_owned();
        return Ok(notice);
    };
    let elapsed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(io::Error::other)?;
    let seconds = elapsed.as_secs();
    let now = i64::try_from(seconds).map_err(io::Error::other)?;
    let session = screen.model.session.as_deref();
    let ctx = command_host::context(
        invocation,
        session,
        &screen.views.listeners,
        now,
        &screen.views.settings,
    );
    let ctx = match responsive(terminal, events, screen, execution, ctx).await? {
        Ok(context) => context,
        Err(error) => {
            let notice = format!("Cannot load command context: {error}");
            return Ok(notice);
        }
    };
    let id = commands::invocation_id(invocation).clone();
    let args = commands::invocation_args(invocation).to_owned();
    let runtime = screen.views.session.clone();
    let task = command_host::execute(&runtime, &active, id, args, ctx);
    let text = match responsive(terminal, events, screen, execution, task).await? {
        Ok(text) => text,
        Err(error) => format!("commands.gleam: {error}"),
    };
    Ok(text)
}

async fn local_action(
    invocation: &commands::Invocation,
    state: &mut session::Session,
    screen: &mut Screen,
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
) -> Result<bool, Error> {
    let command = commands::invocation_target(invocation);
    let name = commands::invocation_slash(invocation);
    let arguments = commands::invocation_args(invocation);
    match command {
        ResolvedTarget::ApiKeys => {
            let view = live::value(&screen.views.prompt);
            match api_keys::open(&view) {
                Ok(dialog) => {
                    let keys = credentials::Dialog::Keys(dialog);
                    screen.credentials = Some(keys);
                }
                Err(error) => {
                    let message = error.to_string();
                    show_text(screen, &message);
                }
            }
        }
        ResolvedTarget::Context => {
            let mut turns = context::outline(&state.conversation);
            turns.reopened = screen.model.history == ui::History::Reopened;
            let opened = ui::Message::ContextOpened(turns);
            ui::update(&mut screen.model, opened);
        }
        ResolvedTarget::Extension => session::command(&state.execution, name, arguments),
        ResolvedTarget::Help | ResolvedTarget::Notice | ResolvedTarget::PeerNotice => {
            let notice =
                execute_notice(screen, invocation, terminal, events, &mut state.execution).await?;
            show_text(screen, &notice);
        }
        ResolvedTarget::Subagents => show_roster(screen, &mut state.execution).await,
        ResolvedTarget::Palette => {
            let palette = editor::Palette::default();
            screen.model.palette = Some(palette);
        }
        ResolvedTarget::Editor(binding) => {
            let pressed = ui::Key {
                name: String::new(),
                now: tokio::time::Instant::now(),
                shortcut: editor::Shortcut::Key {
                    binding: *binding,
                    behavior: editor::KeyBehavior::Edit,
                },
            };
            let message = ui::Message::Key(pressed);
            ui::update(&mut screen.model, message);
        }
        ResolvedTarget::Model(action) => {
            if let Err(error) = extensions::select(&mut screen.views.settings, action, true) {
                let reason = error.to_string();
                show_text(screen, &reason);
            }
        }
        ResolvedTarget::Jobs => {
            let registry = session::registry(&state.execution);
            let file = screen.views.handlers.with_file_name("agent.gleam");
            let task = job_view::open(registry, file);
            match responsive(terminal, events, screen, &mut state.execution, task).await? {
                Ok(view) => screen.log = Some(view),
                Err(error) => show_text(screen, &error),
            }
        }
        ResolvedTarget::Cache
        | ResolvedTarget::Instructions
        | ResolvedTarget::New
        | ResolvedTarget::Continue
        | ResolvedTarget::Reload
        | ResolvedTarget::Sessions
        | ResolvedTarget::Usage => return Ok(false),
    }
    Ok(true)
}

fn begin_exit(terminal: &mut Render<'_>, screen: &mut Screen) -> Result<(), Error> {
    screen.flow = Flow::Exit;
    let notice = screen.views.interface.closing.clone();
    show_text(screen, &notice);
    terminal(screen, false)
}

fn provider_ready(screen: &Screen) -> bool {
    extensions::settled_generation(&screen.views.settings).is_some()
}

async fn provider_settled(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    execution: &mut session::Execution,
) -> Result<bool, Error> {
    while extensions::loading(&screen.views.settings) {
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
        Notice::Subscriptions(profile) => {
            if screen.credentials.is_none() {
                let bus = screen.views.bus.clone();
                let dialog = crate::subscriptions::manage(profile, bus);
                let boxed = Box::new(dialog);
                let subscriptions = credentials::Dialog::Subscriptions(boxed);
                screen.credentials = Some(subscriptions);
            }
        }
        Notice::Quotas(provider) => replace_quotas(screen, &provider),
        Notice::Cards(body, rows) => {
            let badges = rows.clone();
            let row = crate::transcript::Row::Cards(badges);
            screen.model.transcript.rows.push(row);
            if let Some(text) = body {
                let pending = PendingSubmission::Cards(text, rows);
                screen.submissions.push_back(pending);
            }
        }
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
    let destination = if shown {
        screen.views.interface.settled
    } else {
        screen.views.interface.complete
    };
    let notice = match destination {
        Destination::Hidden => return,
        Destination::Tools => Notice::Tool(text),
        Destination::Chat => Notice::Feedback(text),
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
        &mut views.settings,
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
    origin: crate::events::TurnOrigin,
) -> Result<ui::TurnOutcome, Error> {
    let (request, execution) = work;
    let provider = extensions::active(&screen.views.settings).clone();
    let Some(parent) = setup_workers(screen, client, port)? else {
        return Ok(ui::TurnOutcome::Failed);
    };
    let begin = ui::Message::Begin(&provider);
    ui::update(&mut screen.model, begin);
    screen.flow = Flow::Idle;
    let registry = session::registry(execution);
    let (sender, controls) = tokio::sync::mpsc::channel(1);
    let mut history = std::mem::take(request);
    let owner = parent.clone();
    let (mut turn, task) = session::connect_turn(&parent, execution, |channels| {
        let (mut reply, result) = tokio::sync::oneshot::channel();
        let run = async move {
            let response =
                session::execute(&owner, &provider, &mut history, &registry, origin, channels);
            tokio::select! {
                biased;
                () = reply.closed() => {},
                value = response => { drop(reply.send(value)); }
            }
            history
        };
        let scoped = ui_control::TERMINAL.scope(sender, run).in_current_span();
        let task = tokio::spawn(scoped);
        let wait = async move { result.await? };
        (wait, task)
    });
    let result = present(terminal, screen, events, &mut turn, execution, controls).await;
    session::close(turn, |delta| {
        let event = if let chat::Update::Steered(message) = delta {
            ui::Message::Retain(message)
        } else {
            let update = session::Event::Update(delta);
            ui::Message::Agent(update)
        };
        update(screen, event);
    })
    .await;
    let restore = async {
        *request = task.await?;
        Ok::<(), Error>(())
    };
    responsive(terminal, events, screen, execution, restore).await??;
    result
}

async fn workflow(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    state: &mut session::Session,
    action_name: &str,
) -> Result<Option<SessionStep>, Error> {
    let event = Policy::Workflow {
        command: action_name.to_owned(),
        pending: !editor::draft(&screen.model.editor).is_empty(),
        empty: state.conversation.history.is_empty(),
    };
    let file = screen.views.handoff.clone();
    let file = file.as_path();
    let path = Some(file);
    let policy = handoff::decide(path, event);
    let result = responsive(terminal, events, screen, &mut state.execution, policy).await?;
    if matches!(screen.flow, Flow::Exit) {
        return Ok(None);
    }
    match result {
        Ok(Decision::Step(step)) => {
            let selected = Some(step);
            Ok(selected)
        }
        Ok(Decision::Skip | Decision::Text(_) | Decision::Projection(..) | Decision::Sizes(..)) => {
            show_text(screen, "context.gleam: expected a workflow decision");
            Ok(None)
        }
        Err(error) => {
            let detail = error.to_string();
            let feedback = Feedback::Handoff(detail);
            report_feedback(terminal, events, screen, &mut state.execution, feedback).await?;
            Ok(None)
        }
    }
}

fn session_route(invocation: &commands::Invocation) -> Option<&str> {
    let route = match commands::invocation_target(invocation) {
        ResolvedTarget::New => "new",
        ResolvedTarget::Continue => "resume",
        ResolvedTarget::Sessions => "sessions",
        ResolvedTarget::ApiKeys
        | ResolvedTarget::Cache
        | ResolvedTarget::Context
        | ResolvedTarget::Editor(_)
        | ResolvedTarget::Extension
        | ResolvedTarget::Help
        | ResolvedTarget::Instructions
        | ResolvedTarget::Jobs
        | ResolvedTarget::Model(_)
        | ResolvedTarget::Notice
        | ResolvedTarget::PeerNotice
        | ResolvedTarget::Palette
        | ResolvedTarget::Reload
        | ResolvedTarget::Subagents
        | ResolvedTarget::Usage => return None,
    };
    Some(route)
}

async fn session_action(
    events: &mut Input<'_>,
    terminal: &mut Render<'_>,
    route: (&str, picker::Intent, String),
    screen: &mut Screen,
    state: &mut session::Session,
) -> Result<Option<Request>, Error> {
    let (action_name, intent, arguments) = route;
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
                session::Transition::New,
            )
            .await?;
        }
        SessionStep::Notice(notice) => show_text(screen, &notice),
        SessionStep::Pick => {
            pick_session(terminal, events, screen, state, intent).await?;
        }
        SessionStep::Reference => {
            let request = reference_request(terminal, events, screen, state, &arguments);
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
                    let detail = error.to_string();
                    let event = Feedback::Resume(detail);
                    report_feedback(terminal, events, screen, &mut state.execution, event).await?;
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
            return handoff_request(terminal, events, screen, state).await;
        }
    }
    Ok(None)
}

async fn pick_session(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    state: &mut session::Session,
    intent: picker::Intent,
) -> Result<(), Error> {
    let command = match intent {
        picker::Intent::Resume => screen.views.interface.resume.clone(),
        picker::Intent::Reference => screen.views.interface.reference.clone(),
    };
    let opened = ui::Message::SessionsOpened(intent, command);
    ui::update(&mut screen.model, opened);
    let loading = sessions::entries(&state.root, &state.project);
    let listing = match responsive(terminal, events, screen, &mut state.execution, loading).await? {
        Ok(mut entries) => {
            if matches!(intent, picker::Intent::Reference)
                && let Some(current) = &screen.model.session
            {
                entries.retain(|entry| entry.id != *current);
            }
            Ok(entries)
        }
        Err(error) => {
            let detail = error.to_string();
            let event = Feedback::Sessions(detail);
            let reason =
                failure_notice(terminal, events, screen, &mut state.execution, event).await?;
            Err(reason)
        }
    };
    let listed = ui::Message::SessionsListed(listing);
    ui::update(&mut screen.model, listed);
    Ok(())
}

async fn reference_request(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    state: &mut session::Session,
    id: &str,
) -> Result<Option<Request>, Error> {
    if !sendable(terminal, events, screen, state).await? {
        return Ok(None);
    }
    let preparation = sessions::find(&state.root, &state.project, id);
    let execution = &mut state.execution;
    if let Err(error) = responsive(terminal, events, screen, execution, preparation).await? {
        let detail = error.to_string();
        let event = Feedback::Reference(detail);
        report_feedback(terminal, events, screen, execution, event).await?;
        return Ok(None);
    }
    if matches!(screen.flow, Flow::Exit) {
        return Ok(None);
    }
    let session_id = id.to_owned();
    let request = Request::Reference(session_id);
    let pending = Some(request);
    Ok(pending)
}

async fn handoff_request(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    state: &mut session::Session,
) -> Result<Option<Request>, Error> {
    if !sendable(terminal, events, screen, state).await? {
        return Ok(None);
    }
    if config::options().no_session || state.conversation.saved_id.is_none() {
        let reason = "Handoff requires a saved conversation".to_owned();
        let event = Feedback::Handoff(reason);
        report_feedback(terminal, events, screen, &mut state.execution, event).await?;
        return Ok(None);
    }
    let request = Some(Request::Handoff);
    Ok(request)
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
    failure: fn(String) -> Feedback,
) -> Result<Option<session::Execution>, Error> {
    match session::retire(execution) {
        Ok(foreground) => {
            let retired = Some(foreground);
            Ok(retired)
        }
        Err(error) => {
            let detail = error.to_string();
            let event = failure(detail);
            report_feedback(terminal, events, screen, execution, event).await?;
            Ok(None)
        }
    }
}

async fn reset(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    state: &mut session::Session,
    conversation: Conversation,
    transition: session::Transition,
) -> Result<bool, Error> {
    let Some(prepared) =
        current_instructions(terminal, events, screen, &mut state.execution).await?
    else {
        return Ok(false);
    };
    let loaded = match prepared {
        Ok(value) => value,
        Err(error) => {
            let detail = error.to_string();
            let event = Feedback::Reset(detail);
            report_feedback(terminal, events, screen, &mut state.execution, event).await?;
            return Ok(false);
        }
    };
    let Some(mut foreground) = retire_workers(
        terminal,
        events,
        screen,
        &mut state.execution,
        Feedback::Reset,
    )
    .await?
    else {
        return Ok(false);
    };
    let replacement = session::replace(state, conversation, transition);
    let replacement = Box::pin(replacement);
    let result = responsive(terminal, events, screen, &mut foreground, replacement).await?;
    if let Err(error) = result {
        let detail = error.to_string();
        let event = Feedback::Reset(detail);
        report_feedback(terminal, events, screen, &mut state.execution, event).await?;
        return Ok(false);
    }
    screen.model.history = ui::History::Unsaved;
    screen.views.instructions_for = None;
    if extensions::settled_generation(&screen.views.settings) == Some(loaded.generation) {
        state.conversation.instructions = loaded.snapshot;
        screen.views.instructions_for = Some(loaded.generation);
    }
    if matches!(transition, session::Transition::New) {
        extensions::new_conversation(&mut screen.views.settings);
        selection_changed(screen);
    }
    screen.views.listeners = listener_view(&state.execution);
    screen.views.sample = choose(&screen.views);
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
    if !conversation.history.is_empty() && conversation.saved_id.is_some() {
        screen.model.history = ui::History::Reopened;
    }
    let records = &conversation.journal.requests;
    let usage = ui::Message::RestoredUsage(records);
    ui::update(&mut screen.model, usage);
    let history = &conversation.history;
    let start = history
        .iter()
        .rposition(|item| item.get("role").and_then(serde_json::Value::as_str) == Some("user"));
    let (older, recent) = match start {
        Some(index) => history.split_at(index),
        None => history.split_at(0),
    };
    let internal = screen.views.interface.internal_role.clone();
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
    let mut foreground = session::execution(false);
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
                let detail = error.to_string();
                let event = Feedback::Startup(detail);
                report_feedback(terminal, events, screen, &mut foreground, event).await?;
            }
        }
    }
    let selected = match opening {
        sessions::Opening::Reference(id) => Some((picker::Intent::Reference, id)),
        sessions::Opening::Resume(id) => Some((picker::Intent::Resume, id)),
        sessions::Opening::Exact(_) | sessions::Opening::Fresh | sessions::Opening::Latest => None,
    };
    if let Some((intent, id)) = selected {
        let selection = picker::Selection {
            intent,
            id: id.clone(),
        };
        let pending = PendingSubmission::Session(selection);
        screen.submissions.push_back(pending);
    }
    if let Some(result) = current_instructions(terminal, events, screen, &mut foreground).await? {
        match result {
            Ok(loaded) => {
                conversation.instructions = loaded.snapshot;
                screen.views.instructions_for = Some(loaded.generation);
            }
            Err(error) => {
                let detail = error.to_string();
                let event = Feedback::Reload(detail);
                report_feedback(terminal, events, screen, &mut foreground, event).await?;
            }
        }
    }
    Ok(conversation)
}

fn slash_command(
    registry: &commands::Registry,
    draft: &str,
) -> Result<commands::Invocation, commands::Rejection> {
    let raw = draft.trim();
    let (name, args) = match raw.split_once(char::is_whitespace) {
        Some(parts) => parts,
        None => (raw, ""),
    };
    commands::invoke_slash(registry, name, args)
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
        let mut turns = context::outline(conversation);
        turns.reopened = screen.model.history == ui::History::Reopened;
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
    let detail = error.to_string();
    let event = Feedback::Selection(detail);
    let warning = failure_notice(terminal, events, screen, &mut state.execution, event).await?;
    let failure = Some(warning);
    Ok(failure)
}

async fn edits_restricted(screen: &mut Screen) -> bool {
    let provider = extensions::active(&screen.views.settings);
    let directory = screen.views.handlers.parent();
    let notice = match crate::handoff::restriction(directory, &provider, true).await {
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
    screen: &mut Screen,
    state: &session::Session,
    command: &ResolvedTarget,
) -> Result<bool, Error> {
    if matches!(command, ResolvedTarget::Context) && edits_restricted(screen).await {
        return Ok(true);
    }
    let metrics = measurements::metrics(&screen.model.measurements);
    if let Some(notice) = context_command(
        &screen.views.handlers,
        &screen.views.settings,
        &state.conversation,
        command,
        metrics,
    )
    .await
    {
        show_text(screen, &notice);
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
    if screen.views.instructions_for == extensions::generation(&screen.views.settings) {
        return Ok(true);
    }
    let Some(result) = current_instructions(terminal, events, screen, &mut state.execution).await?
    else {
        return Ok(false);
    };
    match result {
        Ok(loaded) => {
            state.conversation.instructions = loaded.snapshot;
            screen.views.instructions_for = Some(loaded.generation);
            return Ok(true);
        }
        Err(error) => {
            let execution = &mut state.execution;
            let detail = error.to_string();
            let event = Feedback::Reload(detail);
            report_feedback(terminal, events, screen, execution, event).await?;
        }
    }
    Ok(false)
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
    if extensions::current_generation(&screen.views.settings).is_none() {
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
    let Some(active) = live::value(&screen.views.commands) else {
        show_text(screen, "Commands unavailable");
        return Ok(None);
    };
    let registry = commands::active_registry(&active);
    let result = if submitted.trim_start().starts_with('/') {
        slash_command(registry, &submitted)
    } else {
        let session = screen.views.session.clone();
        let transform = command_host::transform(&session, &active, submitted);
        match responsive(terminal, events, screen, &mut state.execution, transform).await? {
            _ if matches!(screen.flow, Flow::Exit) => return Ok(None),
            Ok(InputDecision::Send(draft)) => {
                if !sendable(terminal, events, screen, state).await? {
                    restore(screen, draft);
                    return Ok(None);
                }
                let request = Request::Message(draft);
                let sent = Some(request);
                return Ok(sent);
            }
            Ok(InputDecision::Invoke { id, args }) => commands::invoke_id(registry, &id, &args),
            Ok(InputDecision::Notice(text) | InputDecision::Reject(text)) => {
                show_text(screen, &text);
                return Ok(None);
            }
            Err(error) => {
                let notice = format!("commands.gleam: {error}");
                show_text(screen, &notice);
                return Ok(None);
            }
        }
    };
    match result {
        Ok(invocation) => handle_command(events, screen, state, &invocation, terminal).await,
        Err(error) => {
            let notice = error.to_string();
            show_text(screen, &notice);
            Ok(None)
        }
    }
}

async fn handle_command(
    events: &mut Input<'_>,
    screen: &mut Screen,
    state: &mut session::Session,
    invocation: &commands::Invocation,
    terminal: &mut Render<'_>,
) -> Result<Option<Request>, Error> {
    let command = commands::invocation_target(invocation);
    let args = commands::invocation_args(invocation);
    if instruction_command(terminal, events, screen, state, command).await?
        || handle_context(screen, state, command).await?
        || local_action(invocation, state, screen, terminal, events).await?
    {
        return Ok(None);
    }
    let Some(action) = session_route(invocation) else {
        return Ok(None);
    };
    let route = (action, picker::Intent::Resume, args.to_owned());
    let task = session_action(events, terminal, route, screen, state);
    Box::pin(task).await
}

#[tracing::instrument]
pub async fn run(
    worker: &std::path::Path,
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
        let task = drive(
            worker,
            &mut events,
            &mut render,
            port,
            extensions_dir,
            &opening,
        );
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

fn deliver_previews(screen: &mut Screen) {
    use crate::{
        listeners::debug::Event,
        transcript::{self, Delivery, Row},
    };
    use pank_gleam::contracts::listener::Presentation;
    let model = &mut screen.model;
    for event in crate::listeners::registry::drain(&screen.views.listeners) {
        match event {
            Event::Clear => {
                transcript::clear_previews(&mut model.transcript);
                crate::feedback::clear_previews(&mut model.feedback);
            }
            Event::Assistant(text) => {
                let row = Row::Assistant(text);
                transcript::preview(&mut model.transcript, row);
            }
            Event::Present(Presentation::Cards(cards)) => {
                let row = Row::Cards(cards);
                transcript::preview(&mut model.transcript, row);
            }
            Event::Present(Presentation::Message(text)) => {
                let row = Row::User(text, Delivery::Sent);
                transcript::preview(&mut model.transcript, row);
            }
            Event::Present(Presentation::Notice(text)) => {
                crate::feedback::preview(&mut model.feedback, &text);
            }
        }
    }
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
    deliver_previews(screen);
    let layout = view(terminal, screen, loading)?;
    ui::update(&mut screen.model, layout);
    Ok(())
}

fn mouse_message(screen: &Screen, mouse: event::MouseEvent) -> ui::Message<'static> {
    let Some(policy) = live::value(&screen.views.mouse) else {
        return ui::Message::Refresh;
    };
    let (kind, button) = match mouse.kind {
        event::MouseEventKind::Down(button) => (bindings::Pointer::Press, button),
        event::MouseEventKind::Drag(button) => (bindings::Pointer::Drag, button),
        event::MouseEventKind::Up(button) => (bindings::Pointer::Release, button),
        event::MouseEventKind::ScrollDown | event::MouseEventKind::ScrollUp => {
            let lines = policy.lines;
            let wheel = if mouse.kind == event::MouseEventKind::ScrollUp {
                editor::Wheel::Up(lines)
            } else {
                editor::Wheel::Down(lines)
            };
            let point = ratatui::layout::Position::new(mouse.column, mouse.row);
            return ui::Message::Wheel(wheel, point);
        }
        event::MouseEventKind::Moved
        | event::MouseEventKind::ScrollLeft
        | event::MouseEventKind::ScrollRight => return ui::Message::Refresh,
    };
    let point = ratatui::layout::Position::new(mouse.column, mouse.row);
    let labelled = screen
        .model
        .scroll_label
        .is_some_and(|area| area.contains(point));
    let event = rules::Event {
        name: "",
        modifiers: mouse.modifiers,
        character: false,
        mode: modal::mode(&screen.model.transcript.tools),
        phase: ui::phase(&screen.model),
        armed: "false",
        draft: editor::draft(&screen.model.editor),
    };
    let matched = policy.rules.iter().find(|rule| {
        rule.event == kind
            && (!rule.left || button == event::MouseButton::Left)
            && (!rule.label || labelled)
            && rules::matches(&event, &rule.conditions)
    });
    let action = match matched.map(|rule| rule.action) {
        Some(bindings::Gesture::Jump) => return ui::Message::Latest,
        Some(bindings::Gesture::Start) => crate::selection::Action::Start,
        Some(bindings::Gesture::Extend) => crate::selection::Action::Extend,
        Some(bindings::Gesture::Copy) => crate::selection::Action::Copy,
        Some(bindings::Gesture::Cancel) => crate::selection::Action::Cancel,
        None => crate::selection::Action::Ignore,
    };
    ui::Message::Select(action, point)
}

pub fn translate(screen: &mut Screen, event: event::Event) -> Result<ui::Message<'static>, Error> {
    let message = match event {
        event::Event::Key(key) if key.kind != event::KeyEventKind::Release => {
            key_message(screen, key)
        }
        event::Event::Paste(text) => ui::Message::Paste(text),
        event::Event::Mouse(mouse) => mouse_message(screen, mouse),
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

fn current_prompt(screen: &Screen) -> Option<crate::events::PromptKind> {
    if screen.credentials.is_some() {
        Some(crate::events::PromptKind::ApiKeys)
    } else if screen.log.is_some() {
        Some(crate::events::PromptKind::LogViewer)
    } else if modal::open(&screen.model.transcript.tools) {
        Some(crate::events::PromptKind::Modal)
    } else if screen.model.palette.is_some() {
        Some(crate::events::PromptKind::Palette)
    } else {
        None
    }
}

fn sync_prompt(screen: &mut Screen, execution: &session::Execution) {
    let next = current_prompt(screen);
    if screen.prompt == next {
        return;
    }
    if let Some(previous) = screen.prompt.take() {
        session::emit_prompt(execution, false, previous);
    }
    if let Some(opened) = next {
        screen.prompt = Some(opened);
        session::emit_prompt(execution, true, opened);
    }
}

fn close_prompt(screen: &mut Screen, execution: &session::Execution) {
    if let Some(previous) = screen.prompt.take() {
        session::emit_prompt(execution, false, previous);
    }
}

fn paint(
    terminal: &mut Render<'_>,
    screen: &mut Screen,
    execution: &mut session::Execution,
) -> Result<(), Error> {
    sync_prompt(screen, execution);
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
        let label = screen.views.interface.prompt.clone();
        let report = herdr::report(state, label)?;
        herdr::publish(&mut screen.views.reporter, report)?;
    }
    terminal(screen, false)
}

async fn queue_invocation(
    screen: &mut Screen,
    execution: &mut session::Execution,
    paused: bool,
    invocation: commands::Invocation,
) {
    let target = commands::invocation_target(&invocation);
    if matches!(target, ResolvedTarget::Subagents) {
        show_roster(screen, execution).await;
    } else if paused && matches!(target, ResolvedTarget::Extension) {
        let name = commands::invocation_slash(&invocation);
        let args = commands::invocation_args(&invocation);
        session::command(execution, name, args);
    } else {
        enqueue_command(screen, invocation);
    }
}

async fn show_roster(screen: &mut Screen, execution: &mut session::Execution) {
    let activity = session::activity(execution, true).await;
    let mut entries = activity
        .workers
        .into_iter()
        .map(|worker| tool_log::worker_json(&worker))
        .collect::<Vec<_>>();
    let Some(active) = live::value(&screen.views.commands) else {
        show_text(screen, "Commands unavailable");
        return;
    };
    let session = screen.views.session.clone();
    let request = Box::pin(async move {
        crate::review::refresh_all(&mut entries).await;
        match command_host::subagent_report(&session, &active, &entries).await {
            Ok(text) => text,
            Err(error) => format!("commands.gleam: {error}"),
        }
    });
    screen.views.roster_request = Some(request);
}

async fn effect(
    screen: &mut Screen,
    execution: &mut session::Execution,
    turn: Option<&mut session::Turn<'_>>,
    message: ui::Message<'_>,
) -> Result<Outcome, Error> {
    let paused = turn.is_some() && ui::paused(&screen.model);
    let outcome = match update(screen, message) {
        ui::Effect::SelectModel(action) => {
            let name = match action {
                editor::SelectionAction::Named(name) => name,
                editor::SelectionAction::Choose(index) => {
                    if extensions::presets(&screen.views.settings)
                        .get(index)
                        .is_none()
                    {
                        show_text(screen, "Preset is no longer configured");
                        return Ok(Outcome::Refresh);
                    }
                    format!("choose:{index}")
                }
            };
            let idle = turn.is_none();
            if let Err(error) = extensions::select(&mut screen.views.settings, &name, idle) {
                let reason = error.to_string();
                show_text(screen, &reason);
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
        ui::Effect::Invoke(invocation) => {
            queue_invocation(screen, execution, paused, invocation).await;
            Outcome::Refresh
        }
        ui::Effect::Queue(message)
        | ui::Effect::Dispatch(Action::Steer(message) | Action::Submit(message))
            if message.trim_start().starts_with('/') =>
        {
            let Some(active) = live::value(&screen.views.commands) else {
                show_text(screen, "Commands unavailable");
                return Ok(Outcome::Refresh);
            };
            let registry = commands::active_registry(&active);
            match slash_command(registry, &message) {
                Ok(invocation) => queue_invocation(screen, execution, paused, invocation).await,
                Err(error) => {
                    let notice = error.to_string();
                    show_text(screen, &notice);
                }
            }
            Outcome::Refresh
        }
        ui::Effect::Fork(fork) => {
            let submission = PendingSubmission::Fork(fork);
            screen.submissions.push_back(submission);
            Outcome::Refresh
        }
        ui::Effect::Picked(selection) => {
            let pending = PendingSubmission::Session(selection);
            screen.submissions.push_back(pending);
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
                let cancelled = ui::Message::Cancelled;
                ui::update(&mut screen.model, cancelled);
                return Outcome::End(ui::TurnOutcome::Cancelled);
            }
        }
        Action::Submit(message) if turn.is_none() => return Outcome::Submit(message),
        Action::Submit(message) => restore(screen, message),
        Action::Steer(message) => {
            if let Some(active) = turn {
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
        let event = session::Event::Update(delta);
        let message = ui::Message::Agent(event);
        update(screen, message);
    });
}

fn control(screen: &mut Screen, request: ui_control::Request) {
    let (action, reply) = match request {
        ui_control::Request::Snapshot(capture) => {
            screen.capture = Some(capture);
            return;
        }
        ui_control::Request::Control(action, reply) => (action, reply),
    };
    if reply.is_closed() {
        return;
    }
    let result = if selected(&screen.views).is_some() {
        let reason = "Clear the debug_ui preview first".to_owned();
        Err(reason)
    } else if screen.credentials.is_some() {
        let reason = "Credential dialog is private".to_owned();
        Err(reason)
    } else {
        crate::terminal_control::apply(
            &mut screen.model,
            &mut screen.log,
            action,
            &screen.views.interface.resume,
        )
    };
    respond(reply, result);
}

fn respond(reply: ui_control::Reply, result: Result<String, String>) {
    if let Err(_undelivered) = reply.send(result) {
        tracing::debug!("UI request cancelled");
    }
}

pub async fn present(
    terminal: &mut Render<'_>,
    screen: &mut Screen,
    events: &mut Input<'_>,
    turn: &mut session::Turn<'_>,
    execution: &mut session::Execution,
    mut controls: tokio::sync::mpsc::Receiver<ui_control::Request>,
) -> Result<ui::TurnOutcome, Error> {
    loop {
        paint(terminal, screen, execution)?;
        let active = Some(&mut *turn);
        let pending = input(events, screen, execution, active);
        let message = tokio::select! {
            message = pending => message?,
            Some(request) = controls.recv() => {
                control(screen, request);
                ui::Message::Refresh
            }
        };
        let updated = matches!(message, ui::Message::Agent(session::Event::Update(_)));
        if !updated {
            apply_ready(screen, turn);
        }
        let current = Some(&mut *turn);
        if let Outcome::End(completed) = effect(screen, execution, current, message).await? {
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

fn take_submission(screen: &mut Screen) -> Option<Submission> {
    if extensions::loading(&screen.views.settings) {
        return None;
    }
    let message = screen.submissions.pop_front()?;
    screen.pending_stop = None;
    let submission = match message {
        PendingSubmission::Cards(text, rows) => {
            let request = Request::Cards(text, rows);
            Submission::Prepared(request)
        }
        PendingSubmission::Fork(fork) => Submission::Fork(fork),
        PendingSubmission::Command(invocation) => Submission::Command(invocation),
        PendingSubmission::Session(selection) => Submission::Session(selection),
        PendingSubmission::Draft(message) => {
            let taken = ui::Message::Dequeue(&message);
            ui::update(&mut screen.model, taken);
            Submission::Draft(message)
        }
    };
    Some(submission)
}

async fn next_message(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    state: &mut session::Session,
) -> Result<Option<Submission>, Error> {
    let mut action = match std::mem::replace(&mut screen.flow, Flow::Idle) {
        Flow::Deciding(task) => Some(task),
        Flow::Exit | Flow::Idle => None,
    };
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
            if let Some(next) = take_submission(screen) {
                let submission = Some(next);
                return Ok(submission);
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
                Ok(true) if extensions::current_generation(&screen.views.settings).is_some() => {
                    screen.pending_stop = None;
                    let request = Request::WorkerNotice;
                    let prepared = Submission::Prepared(request);
                    let notice = Some(prepared);
                    return Ok(notice);
                }
                Ok(false) if screen.submissions.is_empty() => {
                    if let Some(pending) = screen.pending_stop
                        && let Some(active) = session::stop_workers_ready(&state.execution)
                        && (active == 0 || !pending.waiting_for_workers)
                    {
                        settle_stop(screen, &state.execution, pending, active).await;
                    }
                }
                Ok(_) => {}
                Err(error) => {
                    let detail = error.to_string();
                    let event = Feedback::Save(detail);
                    report_feedback(terminal, events, screen, &mut state.execution, event).await?;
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
                    Ok(Some(submission)) => {
                        screen.pending_stop = None;
                        return Ok(Some(submission));
                    }
                    Ok(None) => {}
                    Err(error) => {
                        screen.pending_stop = None;
                        let detail=error.to_string();let event=Feedback::Handoff(detail);
                        report_feedback(terminal, events, screen, execution, event).await?;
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

fn stop_origin(origin: crate::events::TurnOrigin) -> pank_gleam::contracts::stop::Origin {
    match origin {
        crate::events::TurnOrigin::User => pank_gleam::contracts::stop::Origin::User,
        crate::events::TurnOrigin::Compact => pank_gleam::contracts::stop::Origin::Compact,
        crate::events::TurnOrigin::Continuation => {
            pank_gleam::contracts::stop::Origin::Continuation
        }
        crate::events::TurnOrigin::WorkerNotice => {
            pank_gleam::contracts::stop::Origin::WorkerNotice
        }
    }
}

fn stop_outcome(outcome: crate::events::Outcome) -> pank_gleam::contracts::stop::Outcome {
    match outcome {
        crate::events::Outcome::Done => pank_gleam::contracts::stop::Outcome::Done,
        crate::events::Outcome::Cancelled => pank_gleam::contracts::stop::Outcome::Cancelled,
        crate::events::Outcome::Error => pank_gleam::contracts::stop::Outcome::Failed,
    }
}

fn pending_stop(origin: crate::events::TurnOrigin, outcome: crate::events::Outcome) -> PendingStop {
    PendingStop {
        origin,
        outcome,
        waiting_for_workers: false,
    }
}

async fn settle_stop(
    screen: &mut Screen,
    execution: &session::Execution,
    pending: PendingStop,
    active_subagents: u32,
) {
    screen.pending_stop = (active_subagents > 0).then_some(PendingStop {
        waiting_for_workers: true,
        ..pending
    });
    if active_subagents == 0 {
        session::emit_settled(execution, pending.origin, pending.outcome);
    }
    let event = pank_gleam::contracts::stop::Stop {
        origin: stop_origin(pending.origin),
        active_subagents,
        outcome: stop_outcome(pending.outcome),
    };
    let directory = screen.views.handlers.parent();
    match crate::stop::should_notify(directory, event).await {
        Ok(true) => start_stop_hook(screen, execution),
        Ok(false) => {}
        Err(error) => {
            let text = error.to_string();
            show_text(screen, &text);
        }
    }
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
        Request::Cards(text, _) => {
            let body = text.clone();
            return Some(body);
        }
        Request::Message(message) => message,
        Request::Compact | Request::Handoff | Request::Reference(_) | Request::WorkerNotice => {
            return None;
        }
    };
    let sending = ui::Message::Sending(message);
    ui::update(&mut screen.model, sending);
    let draft = message.clone();
    Some(draft)
}

fn submit_request(
    state: &mut session::Session,
    request: &Request,
    draft: Option<String>,
) -> Option<session::Checkpoint> {
    let checkpoint = session::submit(state, draft);
    state.conversation.compact = Some(match request {
        Request::Compact => context::Compact::Manual,
        Request::Handoff => context::Compact::Handoff,
        Request::Reference(id) => {
            let target = id.clone();
            context::Compact::Reference(target)
        }
        Request::Cards(_, rows) => {
            if let Some(item) = state.conversation.history.last_mut() {
                item["display_badges"] = serde_json::json!(rows);
            }
            return checkpoint;
        }
        Request::Message(_) | Request::WorkerNotice => return checkpoint,
    });
    None
}

fn after_reply(screen: &mut Screen, request: &Request, outcome: ui::TurnOutcome) {
    let continuation = matches!(request, Request::Handoff | Request::Reference(_));
    let ui::TurnOutcome::Completed(text) = outcome else {
        return;
    };
    let file = screen.views.handoff.clone();
    let task: AgentAction = Box::pin(async move {
        let file = file.as_path();
        let path = Some(file);
        let event = Policy::Answer {
            continuation,
            text: text.trim().to_owned(),
        };
        let decision = handoff::decide(path, event).await?;
        if matches!(decision, Decision::Skip) {
            return Ok(None);
        }
        let Decision::Step(SessionStep::Handoff) = decision else {
            let reason = handoff::Error::Policy("expected Skip or Handoff");
            let error = Error::Policy(reason);
            return Err(error);
        };
        let submission = Some(Submission::Handoff);
        Ok(submission)
    });
    screen.flow = Flow::Deciding(task);
}

fn fork_history(
    screen: &Screen,
    state: &session::Session,
    fork: &ui::Fork,
) -> Option<Conversation> {
    use crate::transcript::{Delivery, Row};
    if fork.session.as_ref() != Some(&state.id) {
        return None;
    }
    let rows = &screen.model.transcript.rows;
    let Row::User(original, Delivery::Sent) = rows.get(fork.row)? else {
        return None;
    };
    let prompt = rows
        .iter()
        .take(fork.row)
        .filter(|row| matches!(row, Row::User(_, Delivery::Sent)))
        .count();
    context::fork_before(&state.conversation, prompt, original)
}

fn fork_context(screen: &Screen, branch: &Conversation) -> cache::SessionContext {
    let views = &screen.views;
    let provider = extensions::active(&views.settings);
    let window = cache_window(views, &screen.model, &provider);
    let session = session_context(window, &screen.model, &views.settings, &provider);
    let timing = match session {
        cache::SessionContext::Active(data, _) => Some(data),
        cache::SessionContext::Fork(data, ..) => data,
        cache::SessionContext::Budget(..) | cache::SessionContext::Unavailable => None,
    };
    let bytes = handoff::size(context::working(branch));
    let limit = extensions::model_details(&views.settings).context;
    cache::SessionContext::Fork(timing, bytes, limit)
}

async fn fork_request(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    state: &mut session::Session,
    fork: ui::Fork,
) -> Result<Option<Request>, Error> {
    let Some(mut branch) = fork_history(screen, state, &fork) else {
        ui::recover_edit(&mut screen.model, fork);
        show_text(
            screen,
            "Cannot match that prompt to saved history. Your edit was not sent.",
        );
        return Ok(None);
    };
    if !branch.history.is_empty() && !config::options().no_session {
        let session = fork_context(screen, &branch);
        let query = live::query(&screen.views.cache, session);
        let decision = responsive(terminal, events, screen, &mut state.execution, query).await??;
        if !matches!(decision, cache::NextContext::Continue) {
            branch.compact = Some(context::Compact::NextMessage);
        }
    }
    if !sendable(terminal, events, screen, state).await?
        || !reset(
            terminal,
            events,
            screen,
            state,
            branch,
            session::Transition::Switch,
        )
        .await?
    {
        ui::recover_edit(&mut screen.model, fork);
        return Ok(None);
    }
    replay_session(terminal, screen, &state.conversation)?;
    let request = Request::Message(fork.message);
    Ok(Some(request))
}

async fn select_request(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    state: &mut session::Session,
) -> Result<Selection, Error> {
    screen.model.history = match (state.conversation.saved_id.as_ref(), screen.model.history) {
        (None, _) => ui::History::Unsaved,
        (Some(_), ui::History::Reopened) => ui::History::Reopened,
        (Some(_), _) => ui::History::Active,
    };
    let request = match next_message(terminal, events, screen, state).await? {
        None => return Ok(Selection::Exit),
        Some(Submission::Prepared(request)) => {
            if !sendable(terminal, events, screen, state).await? {
                return Ok(Selection::Idle);
            }
            Some(request)
        }
        Some(Submission::Handoff) => handoff_request(terminal, events, screen, state).await?,
        Some(Submission::Session(selection)) => {
            let action = match selection.intent {
                _ if selection.id.is_empty() => "sessions",
                picker::Intent::Resume => "resume",
                picker::Intent::Reference => "reference",
            };
            let route = (action, selection.intent, selection.id);
            let task = session_action(events, terminal, route, screen, state);
            Box::pin(task).await?
        }
        Some(Submission::Command(invocation)) => {
            let task = handle_command(events, screen, state, &invocation, terminal);
            Box::pin(task).await?
        }
        Some(Submission::Fork(fork)) => {
            let task = fork_request(terminal, events, screen, state, fork);
            Box::pin(task).await?
        }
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

fn request_origin(request: &Request) -> (crate::events::TurnOrigin, &'static str) {
    match request {
        Request::Compact => (crate::events::TurnOrigin::Compact, "compact"),
        Request::Handoff | Request::Reference(_) => {
            (crate::events::TurnOrigin::Continuation, "continuation")
        }
        Request::Cards(..) | Request::Message(_) => (crate::events::TurnOrigin::User, "message"),
        Request::WorkerNotice => (crate::events::TurnOrigin::WorkerNotice, "notice"),
    }
}

const fn turn_outcome(completed: &ui::TurnOutcome) -> crate::events::Outcome {
    match completed {
        ui::TurnOutcome::Completed(_) => crate::events::Outcome::Done,
        ui::TurnOutcome::Cancelled => crate::events::Outcome::Cancelled,
        ui::TurnOutcome::Failed => crate::events::Outcome::Error,
    }
}

async fn next_context(
    terminal: &mut Render<'_>,
    events: &mut Input<'_>,
    screen: &mut Screen,
    state: &mut session::Session,
    request: &Request,
) -> Result<Option<context::Compact>, Error> {
    if !matches!(request, Request::Message(_) | Request::Cards(..)) {
        return Ok(None);
    }
    let views = &screen.views;
    let provider = extensions::active(&views.settings);
    let window = cache_window(views, &screen.model, &provider);
    let session = session_context(window, &screen.model, &views.settings, &provider);
    let query = live::query(&views.cache, session);
    let decision = responsive(terminal, events, screen, &mut state.execution, query).await??;
    let reference = match decision {
        cache::NextContext::Continue => None,
        cache::NextContext::Compact(_) => Some(context::Compact::Budget),
        cache::NextContext::Reference(_) => Some(context::Compact::NextMessage),
    };
    Ok(reference)
}

pub async fn drive(
    worker: &std::path::Path,
    events: &mut Input<'_>,
    terminal: &mut Render<'_>,
    port: Option<u16>,
    extensions_dir: Option<std::path::PathBuf>,
    opening: &sessions::Opening,
) -> Result<Option<String>, Error> {
    let (root, extensions, project) = locations(extensions_dir, port)?;

    let mut screen = new_screen(worker, &extensions, port).await?;
    let resume = matches!(opening, sessions::Opening::Latest);
    draw_initial(resume, terminal, &mut screen)?;
    let policy = reqwest::redirect::Policy::none();
    let client = reqwest::Client::builder().redirect(policy).build()?;
    screen.views.status_context = Some((client.clone(), port));
    extensions::start_refresh(&mut screen.views.settings);
    let conversation = startup(terminal, events, &mut screen, &root, &project, opening).await?;
    let resumed = conversation.saved_id.is_some();
    let mut state = session::new(root, project, conversation)?;
    let session = ui::Message::Session(&state.id);
    ui::update(&mut screen.model, session);
    let bus = screen.views.bus.clone();
    let role = extensions::role(&screen.views.settings);
    let reason = if resumed {
        crate::events::StartReason::Resume
    } else {
        crate::events::StartReason::Startup
    };
    session::connect(&mut state, bus, role, reason);
    screen.views.listeners = listener_view(&state.execution);
    screen.views.sample = choose(&screen.views);
    let result = async {
        while !matches!(screen.flow, Flow::Exit) {
            session::activate(&mut state).await?;
            let request = match select_request(terminal, events, &mut screen, &mut state).await? {
                Selection::Exit => break,
                Selection::Idle => continue,
                Selection::Send(request) => request,
            };
            screen.pending_stop = None;
            if matches!(
                request,
                Request::Compact | Request::Cards(..) | Request::Message(_)
            ) {
                start_input_hook(&mut screen, &state.execution);
            }
            let pending_context =
                next_context(terminal, events, &mut screen, &mut state, &request).await?;
            if matches!(screen.flow, Flow::Exit) {
                break;
            }
            let draft = display_request(&mut screen, &request);
            let checkpoint = submit_request(&mut state, &request, draft);
            if pending_context.is_some() {
                state.conversation.compact = pending_context;
            }
            let work = (&mut state.conversation, &mut state.execution);
            let (origin, turn_kind) = request_origin(&request);
            let span = tracing::error_span!("turn", turn_kind);
            let result = run_turn(terminal, &mut screen, events, work, &client, port, origin)
                .instrument(span)
                .await;
            let finished = matches!(&result, Ok(ui::TurnOutcome::Completed(_)));
            let pending = sessions::complete(&mut state.conversation);
            responsive(terminal, events, &mut screen, &mut state.execution, pending).await??;
            session::settle(&mut state, checkpoint, finished);
            if finished && matches!(request, Request::Message(_) | Request::Cards(..)) {
                screen.model.history = ui::History::Active;
            }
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
                let detail = error.to_string();
                let event = Feedback::Save(detail);
                report_feedback(terminal, events, &mut screen, &mut state.execution, event).await?;
                continue;
            }
            if matches!(screen.flow, Flow::Exit) {
                break;
            }
            let outcome = turn_outcome(&completed);
            after_reply(&mut screen, &request, completed);
            let stop = pending_stop(origin, outcome);
            screen.pending_stop = Some(stop);
        }
        Ok(())
    }
    .await;
    close_prompt(&mut screen, &state.execution);
    let cleanup = session::shutdown(&mut state).await;
    outcome::finish(result, cleanup, Error::Multiple)?;
    Ok(state.conversation.saved_id)
}
