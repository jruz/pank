use pank::{chat, context, extensions, orchestration, provider, session, sessions};
use std::{path, time};
use tokio::{fs, time as clock};

pub const WORKFLOW_TIMEOUT: time::Duration = time::Duration::from_secs(120);
const TOOL_START_TIMEOUT: time::Duration = time::Duration::from_secs(60);

#[derive(Clone, Copy)]
pub enum Case {
    Jobs,
    JobsRetirement,
    Workers,
}

struct Core {
    _notices: pank::host::Notices,
    parent: orchestration::Parent,
    provider: provider::Provider,
    state: session::Session,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    Cancelled,
    Done,
    Failed,
}

async fn setup(port: u16, case: Case) -> Core {
    let binary = env!("CARGO_BIN_EXE_pank").as_ref();
    let session = pank::handoff::session(binary);
    pank::runtime::initialize(binary);
    let directory = std::env::current_dir()
        .expect("workspace")
        .join("extensions");
    fs::create_dir(&directory).await.expect("extensions");
    let catalog = include_str!("../../extensions/src/providers/codex/catalog.gleam")
        .replace("gpt-6.2-astra", "builder-model")
        .replace("gpt-6.2-sol", "review-model");
    let codex = directory.join("providers/codex");
    fs::create_dir_all(&codex).await.expect("provider");
    let models = codex.join("catalog.gleam");
    fs::write(models, catalog).await.expect("test catalog");
    let config = directory.join("config.gleam");
    let handlers = directory.join("tools.gleam");
    let instructions = directory.join("instructions.gleam");
    let roles = match case {
        Case::Workers => {
            fs::create_dir_all("../.config/pank").await.expect("config");
            fs::write("../.config/pank/AGENTS.md", "fixture-global-pank")
                .await
                .expect("global");
            fs::write("AGENTS.md", "fixture-resumed")
                .await
                .expect("project");
            let tools = include_str!("../../extensions/src/tools.gleam");
            let (before, after) = tools
                .split_once("read(strategy),")
                .expect("built-in read registration");
            let registry = format!("{before}{after}");
            fs::write(&handlers, registry).await.expect("registry");
            let directory = directory.join("listeners");
            fs::create_dir(&directory).await.expect("listeners");
            let path = directory.join("reader.gleam");
            fs::write(path, include_str!("../fixtures/read_override.gleam"))
                .await
                .expect("custom read");
            include_str!("../fixtures/roles.gleam")
        }
        Case::Jobs | Case::JobsRetirement => {
            fs::write("example.txt", "fixture-stage")
                .await
                .expect("file");
            include_str!("../fixtures/jobs.gleam")
        }
    };
    fs::write(&config, roles).await.expect("role config");
    let sources = pank::config::Sources {
        options: pank::config::Options::default(),
        config: Some(config),
        discover: true,
        files: std::collections::BTreeMap::new(),
    };
    pank::config::configure(sources).expect("sources");
    let mut settings = extensions::settings_in(&directory).await.expect("settings");
    extensions::refresh(&mut settings).await;
    assert!(extensions::error(&settings).is_none());
    let definitions = extensions::configured_roles(&mut settings).expect("roles");
    let client = reqwest::Client::new();
    let local = Some(port);
    let window = std::num::NonZeroU32::new(272_000).expect("window");
    let parent = orchestration::parent(
        definitions,
        window,
        &client,
        local,
        &handlers,
        &instructions,
    )
    .expect("parent");
    let provider = provider::preset("codex/gpt-6.3-astra:medium").expect("provider");
    let root = path::PathBuf::from("../.config/pank/sessions");
    let project = format!("fixture-{port}");
    let profile = extensions::preview_profile(&settings).expect("profile");
    let history = context::Conversation {
        instructions: pank::instructions::load(&profile, &instructions)
            .await
            .expect("instructions"),
        ..context::Conversation::default()
    };
    let mut state = session::new(root, project, history).expect("new");
    session::activate(&mut state).await.expect("activate");
    let changes = pank::watch::extensions(&directory).expect("watch");
    let (bus, notices) = pank::host::start(&directory, &changes, local, &session);
    session::connect(&mut state, bus, None, pank::events::StartReason::Startup);
    Core {
        _notices: notices,
        parent,
        provider,
        state,
    }
}

async fn signal(name: &str) {
    let marker = path::Path::new("..").join(name);
    fs::write(marker, "").await.expect("signal");
}

async fn tool_started() {
    let start = async {
        while !fs::try_exists("tool-started").await.expect("marker") {
            let interval = time::Duration::from_millis(5);
            clock::sleep(interval).await;
        }
    };
    clock::timeout(TOOL_START_TIMEOUT, start)
        .await
        .expect("shell tool did not start");
}

async fn worker_pair(execution: &mut session::Execution, first: &str, second: &str) -> bool {
    let activity = session::activity(execution, true).await;
    let seen = |label: &str| {
        activity
            .workers
            .iter()
            .any(|worker| worker.output.contains(label))
    };
    seen(first) && seen(second)
}

async fn events(
    turn: &mut session::Turn<'_>,
    execution: &mut session::Execution,
    draft: Option<&str>,
    jobs: &mut Vec<String>,
) -> Outcome {
    let mut text = String::new();
    let mut released = false;
    loop {
        let active = Some(&mut *turn);
        let event = session::poll(active, execution).await.expect("event");
        match event {
            session::Event::Finished(Ok(_)) => return Outcome::Done,
            session::Event::Finished(Err(error)) => {
                assert_eq!(draft, Some("failed submission"), "{error}");
                return Outcome::Failed;
            }
            session::Event::Job(notice) => {
                if notice.text.contains("Background job 1 finished") {
                    signal("success-delivered").await;
                }
                jobs.push(notice.text);
            }
            session::Event::WorkersChanged if draft == Some("bulk") && !released => {
                if worker_pair(execution, "interrupted-Phase 1", "interrupted-Phase 2").await {
                    signal("allow-close").await;
                    released = true;
                }
            }
            session::Event::Update(chat::Update::MessageUpdate(delta)) => {
                text.push_str(&delta);
                match text.as_str() {
                    "notice ready" => {
                        let steering = "notice steering".to_owned();
                        session::steer(turn, steering);
                        signal("notice-steered").await;
                    }
                    "partial-parent" => {
                        let steering = "cancel steering".to_owned();
                        session::steer(turn, steering);
                        return Outcome::Cancelled;
                    }
                    _ if text.ends_with("cancel notice") => return Outcome::Cancelled,
                    _ => {}
                }
            }
            session::Event::Update(_)
            | session::Event::JobsChanged
            | session::Event::WorkersChanged
            | session::Event::Progress(_) => {}
        }
    }
}

async fn exchange(core: &mut Core, draft: Option<&str>, expected: Outcome) -> Vec<String> {
    let mut jobs = Vec::new();
    let submitted = draft.map(str::to_owned);
    let run = session::exchange(
        &mut core.state,
        submitted,
        async |state| {
            let history = &mut state.conversation;
            let origin = if draft.is_some() {
                pank::events::TurnOrigin::User
            } else {
                pank::events::TurnOrigin::WorkerNotice
            };
            let mut turn = session::start(
                &core.parent,
                &core.provider,
                history,
                &state.execution,
                origin,
            );
            if draft == Some("failed submission") {
                let steering = "failure steering".to_owned();
                session::steer(&turn, steering);
                signal("failure-steered").await;
            }
            let outcome = if draft == Some("hang") {
                tokio::select! {
                    ()=tool_started()=>Outcome::Cancelled,
                    result=events(&mut turn,&mut state.execution,draft,&mut jobs)=>result,
                }
            } else {
                events(&mut turn, &mut state.execution, draft, &mut jobs).await
            };
            session::close(turn, |_| {}).await;
            Ok::<_, session::Error>(outcome)
        },
        |outcome| *outcome == Outcome::Done,
    );
    let deadline = time::Duration::from_secs(40);
    let completed = clock::timeout(deadline, run).await;
    assert!(completed.is_ok(), "exchange timed out for {draft:?}");
    let (result, saved) = completed.expect("deadline");
    saved.expect("save");
    assert_eq!(result.expect("exchange"), expected, "{draft:?}");
    jobs
}

async fn notice(state: &mut session::Session, expected: &str) {
    while !session::capture(state).await.expect("capture") {
        session::poll(None, &mut state.execution)
            .await
            .expect("worker");
    }
    let saved = sessions::resume(&state.root, &state.project)
        .await
        .expect("pending");
    assert_eq!(saved.pending_notices.len(), 1);
    assert!(
        saved
            .pending_notices
            .first()
            .expect("notice")
            .contains(expected)
    );
}

async fn resume(state: &mut session::Session) {
    let saved = sessions::resume(&state.root, &state.project)
        .await
        .expect("resume");
    session::replace(state, saved, session::Transition::Switch)
        .await
        .expect("replace");
}

async fn histories() -> Vec<(String, String)> {
    let mut parents = fs::read_dir("../.config/pank/subagents")
        .await
        .expect("workers");
    let mut histories = Vec::new();
    while let Some(parent) = parents.next_entry().await.expect("parent") {
        let directory = parent.path();
        let mut files = fs::read_dir(directory).await.expect("workers");
        while let Some(file) = files.next_entry().await.expect("transcript") {
            let path = file.path();
            let name = file.file_name().into_string().expect("file name");
            let history = fs::read_to_string(path).await.expect("history");
            histories.push((name, history));
        }
    }
    histories
}

async fn workers(core: &mut Core, port: u16) {
    let draft = Some("delegate");
    exchange(core, draft, Outcome::Done).await;
    reload_worker_config(core).await;
    finish_workers(core, port).await;
}

async fn reload_worker_config(core: &mut Core) {
    let file = path::Path::new("extensions/config.gleam");
    let original = fs::read_to_string(file).await.expect("original config");
    let mut settings = extensions::settings().await.expect("provider");
    fs::write(file, "invalid config").await.expect("invalidate");
    extensions::refresh(&mut settings).await;
    assert!(extensions::error(&settings).is_some());
    signal("worker-release").await;
    notice(&mut core.state, "result-a").await;
    fs::write(file, original).await.expect("restore");
    extensions::refresh(&mut settings).await;
    assert!(extensions::error(&settings).is_none());
    core.provider = extensions::active(&settings);
    signal("draft-submitted").await;
}

async fn finish_workers(core: &mut Core, port: u16) {
    let retry = Some("draft-recovery");
    exchange(core, retry, Outcome::Done).await;
    notice(&mut core.state, "result-b").await;
    exchange(core, None, Outcome::Cancelled).await;
    session::shutdown(&mut core.state).await.expect("shutdown");
    super::verify_pending(port).await;
    let saved = histories().await;
    assert_eq!(saved.len(), 2);
    assert!(saved.iter().any(|(_,history)|history.contains("result-b") && history.contains("review-probe-01")));
    resume(&mut core.state).await;
    assert!(session::capture(&mut core.state).await.expect("restored"));
    exchange(core, None, Outcome::Done).await;
    cancel_workers(core).await;
}

async fn cancel_during_input(execution: &mut session::Execution) {
    let root = path::Path::new("extensions");
    let executable = env!("CARGO_BIN_EXE_pank").as_ref();
    let mut screen = pank::terminal::new_screen(executable, root, None)
        .await
        .expect("terminal");
    let count: usize = 128;
    let input = std::iter::repeat_n(crossterm::event::Event::FocusGained, count).map(Ok);
    let mut events = futures_util::stream::iter(input);
    session::stop_workers(execution);
    for _ in 0..count {
        let event = pank::terminal::input(&mut events, &mut screen, execution, None)
            .await
            .expect("concurrent input");
        pank::terminal::update(&mut screen, event);
        tokio::task::yield_now().await;
    }
}

async fn cancel_workers(core: &mut Core) {
    let draft = Some("bulk");
    exchange(core, draft, Outcome::Done).await;
    let execution = &mut core.state.execution;
    while !worker_pair(execution, "interrupted-Phase 3", "interrupted-Phase 4").await {
        session::poll(None, execution)
            .await
            .expect("worker replies");
    }
    let input = cancel_during_input(execution);
    Box::pin(input).await;
    let verify = Some("verify");
    exchange(core, verify, Outcome::Done).await;
    session::shutdown(&mut core.state).await.expect("shutdown");
    let files = histories().await;
    for phase in 1_u8..=4 {
        let marker = format!("interrupted-Phase {phase}");
        let count = files
            .iter()
            .map(|(_, history)| history.matches(&marker).count())
            .sum::<usize>();
        assert_eq!(count, 1, "{marker}");
    }
}

async fn jobs(core: &mut Core, retire_completed: bool) {
    let draft = Some("job probe");
    let mut notices = exchange(core, draft, Outcome::Done).await;
    fs::write("release-failure", "")
        .await
        .expect("release failed job");
    let execution = &mut core.state.execution;
    while !notices
        .iter()
        .any(|message| message.contains("Background job 3 finished"))
    {
        if let session::Event::Job(notice) = session::poll(None, execution).await.expect("job") {
            notices.push(notice.text);
        }
    }
    assert!(
        notices
            .iter()
            .any(|message| message.contains("Background job 1 finished"))
    );
    assert!(
        notices
            .iter()
            .any(|message| message.contains("Background job 3 finished"))
    );
    let activity = session::activity(execution, false).await;
    assert_eq!(activity.processes, 1);
    assert_eq!(activity.agents, 1);
    session::stop_jobs(execution).await;
    while session::activity(execution, false).await.processes > 0 {
        tokio::task::yield_now().await;
    }
    assert!(session::capture(&mut core.state).await.expect("idle wake"));
    exchange(core, None, Outcome::Done).await;
    assert!(!session::capture(&mut core.state).await.expect("delivered"));
    count_worker_server(core, retire_completed).await;
    job_commands(core).await;
}

async fn contend_release(execution: &mut session::Execution) {
    let root = path::Path::new("extensions");
    let executable = env!("CARGO_BIN_EXE_pank").as_ref();
    let mut screen = pank::terminal::new_screen(executable, root, None)
        .await
        .expect("terminal");
    let foreground = session::retire(execution).expect("retire");
    let locked = session::job_snapshot(&foreground).await;
    assert_eq!(pank::jobs::counts(&locked), (0, 1));
    while let Some(event) = {
        let pending = session::poll(None, execution);
        futures_util::FutureExt::now_or_never(pending)
    } {
        assert!(matches!(
            event.expect("pending job change"),
            session::Event::JobsChanged
        ));
    }
    let focus = Ok(crossterm::event::Event::FocusGained);
    let mut events = futures_util::stream::iter([focus]);
    let event = pank::terminal::input(&mut events, &mut screen, execution, None)
        .await
        .expect("input during release");
    pank::terminal::update(&mut screen, event);
    drop(locked);
    loop {
        let changed = session::poll(None, execution)
            .await
            .expect("release resumed");
        if matches!(changed, session::Event::WorkersChanged) {
            break;
        }
        assert!(matches!(changed, session::Event::JobsChanged));
    }
}

async fn interrupt_completion(execution: &mut session::Execution) {
    let root = path::Path::new("extensions");
    let executable = env!("CARGO_BIN_EXE_pank").as_ref();
    let mut screen = pank::terminal::new_screen(executable, root, None)
        .await
        .expect("terminal");
    finish_worker(execution).await;
    session::stop_workers(execution);
    let registry = session::registry(execution);
    let locked = pank::jobs::snapshot(&registry).await;
    loop {
        let signal = std::sync::atomic::AtomicBool::new(false);
        let delivered = std::sync::Arc::new(signal);
        let ready = std::sync::Arc::clone(&delivered);
        let mut pending = true;
        let mut input = futures_util::stream::poll_fn(move |context| {
            if pending {
                pending = false;
                context.waker().wake_by_ref();
                return std::task::Poll::Pending;
            }
            ready.store(true, std::sync::atomic::Ordering::SeqCst);
            let event = crossterm::event::Event::FocusGained;
            let focus = Ok(event);
            let input = Some(focus);
            std::task::Poll::Ready(input)
        });
        let event = pank::terminal::input(&mut input, &mut screen, execution, None)
            .await
            .expect("completed worker during input");
        let completed = matches!(
            event,
            pank::ui::Message::Agent(session::Event::WorkersChanged)
        );
        pank::terminal::update(&mut screen, event);
        assert!(!delivered.load(std::sync::atomic::Ordering::SeqCst));
        if completed {
            break;
        }
    }
    let mut input = futures_util::stream::iter([Ok(crossterm::event::Event::FocusGained)]);
    let event = pank::terminal::input(&mut input, &mut screen, execution, None)
        .await
        .expect("interrupt completion");
    pank::terminal::update(&mut screen, event);
    drop(locked);
}

async fn retry_checkpoint(state: &mut session::Session) {
    let backup = state.root.with_extension("backup");
    fs::rename(&state.root, &backup)
        .await
        .expect("move sessions");
    fs::write(&state.root, "blocked")
        .await
        .expect("prevent save");
    loop {
        match session::capture(state).await {
            Ok(false) => {
                session::poll(None, &mut state.execution)
                    .await
                    .expect("worker notice");
            }
            result => {
                result.expect_err("checkpoint must fail");
                break;
            }
        }
    }
    fs::remove_file(&state.root).await.expect("unblock");
    fs::rename(backup, &state.root)
        .await
        .expect("restore sessions");
    assert!(
        session::capture(state)
            .await
            .expect("retry without a new notice")
    );
    assert_eq!(state.conversation.pending_notices.len(), 1);
}

async fn finish_worker(execution: &mut session::Execution) {
    while session::activity(execution, false).await.worker_jobs == 0 {
        session::poll(None, execution).await.expect("worker launch");
    }
    signal("finish-under-contention").await;
    while session::activity(execution, false).await.agents > 0 {
        tokio::task::yield_now().await;
    }
}

async fn retire_during_worker_checkpoint(core: &mut Core) {
    let execution = &mut core.state.execution;
    while !fs::try_exists("../worker-followup")
        .await
        .expect("worker followup")
    {
        tokio::task::yield_now().await;
    }
    let directory = fs::File::open("../.config/pank/subagents")
        .await
        .expect("worker directory")
        .into_std()
        .await;
    let locked = tokio::task::spawn_blocking(move || {
        directory.lock().expect("lock worker checkpoint");
        directory
    })
    .await
    .expect("lock task");
    signal("finish-under-contention").await;
    let id = loop {
        let activity = session::activity(execution, true).await;
        if let Some(settling) = activity.workers.iter().find(|worker| {
            worker.output.contains("worker server ready")
                && worker.state == pank_gleam::contracts::chat::WorkerState::Settling
        }) {
            break settling.session.clone().expect("session");
        }
        tokio::task::yield_now().await;
    };
    let mut turn = session::stream(&core.parent, execution, async |channels| {
        let delegation = channels.delegation.expect("delegation");
        let (reply, received) = tokio::sync::oneshot::channel();
        let message =
            serde_json::json!({"action":"steer","id":id,"message":"late checkpoint steering"})
                .to_string();
        let request = pank::delegation::request(&message, 4096)
            .await
            .expect("valid steering request");
        delegation
            .sender
            .send(pank::runtime::Action::Tool { request, reply })
            .await
            .expect("steering action");
        assert_eq!(
            received
                .await
                .expect("steering response")
                .expect("steering"),
            id
        );
        Ok(chat::Reply {
            metrics: chat::Metrics::default(),
            revision: None,
            text: String::new(),
        })
    });
    loop {
        let active = Some(&mut turn);
        if let session::Event::Finished(result) =
            session::poll(active, execution).await.expect("steering")
        {
            result.expect("steering queued");
            break;
        }
    }
    session::close(turn, |_| {}).await;
    drop(locked);
    while session::activity(execution, false).await.agents > 0 {
        tokio::task::yield_now().await;
    }
    session::retire(execution).expect("retire before worker task joins");
    assert_eq!(session::activity(execution, false).await.agents, 0);
}

async fn count_worker_server(core: &mut Core, retire_completed: bool) {
    signal("launch-worker-server").await;
    if retire_completed {
        retire_during_worker_checkpoint(core).await;
    } else {
        let interrupted = interrupt_completion(&mut core.state.execution);
        Box::pin(interrupted).await;
    }
    retry_checkpoint(&mut core.state).await;
    notice(&mut core.state, "worker server ready").await;
    if retire_completed {
        session::finish_workers(&mut core.state)
            .await
            .expect("retire steering");
        assert!(
            core.state
                .conversation
                .pending_notices
                .iter()
                .any(|notice| notice.contains("Rejected steering: late checkpoint steering"))
        );
    }
    let settled = session::activity(&mut core.state.execution, false).await;
    if retire_completed {
        assert_eq!(
            (settled.agents, settled.worker_jobs, settled.processes),
            (0, 0, 0)
        );
    } else {
        assert_eq!(
            (settled.agents, settled.worker_jobs, settled.processes),
            (0, 1, 0)
        );
        let retiring = contend_release(&mut core.state.execution);
        Box::pin(retiring).await;
    }
    let retired = session::activity(&mut core.state.execution, false).await;
    assert_eq!((retired.worker_jobs, retired.processes), (0, 0));
    session::stop_jobs(&core.state.execution).await;
    while session::activity(&mut core.state.execution, false)
        .await
        .processes
        > 0
    {
        tokio::task::yield_now().await;
    }
}

async fn job_commands(core: &mut Core) {
    let execution = &mut core.state.execution;
    let agent = path::Path::new("extensions/agent.gleam");
    let stopped = session::job_command(
        execution,
        agent,
        "background_list",
        r#"{"include_completed":true}"#,
    )
    .await;
    assert!(!stopped.contains("Background job 2"), "{stopped}");
    assert!(stopped.contains("Background job 1\n1. Exited (0)"));
    let inspect = session::job_command(execution, agent, "background_status", r#"{"id":1}"#).await;
    assert!(inspect.contains("\njob-output"));
    let override_source=include_str!("../../extensions/src/agent.gleam").replace("command(route, args)",r#"d.Parsed("{\"op\":\"launch\",\"mode\":\"single\",\"interval_ms\":5000,\"request\":{\"commands\":[{\"command\":\"sleep 60\"}]}}")"#);
    fs::write(agent, override_source)
        .await
        .expect("launch policy");
    session::job_command(execution, agent, "jobs", "").await;
    assert_eq!(session::activity(execution, false).await.processes, 1);
    fs::remove_file(agent).await.expect("remove policy");
    resume(&mut core.state).await;
    let active = session::job_command(&core.state.execution, agent, "background_list", "{}").await;
    assert!(active.contains("Background job 5\n1. Running"));
    let fresh = context::Conversation::default();
    session::replace(&mut core.state, fresh, session::Transition::Switch)
        .await
        .expect("replace");
    let current = &core.state.execution;
    let running = session::job_command(current, agent, "background_status", r#"{"id":5}"#).await;
    assert!(running.contains("Background job 5 running"));
    let output = session::job_command(current, agent, "background_status", r#"{"id":1}"#).await;
    assert!(output.contains("job-output"));
    session::stop_jobs(current).await;
    interrupted_turns(core).await;
}

async fn interrupted_turns(core: &mut Core) {
    let execution = &mut core.state.execution;
    while session::activity(execution, false).await.processes > 0 {
        session::poll(None, execution).await.expect("job stop");
    }
    let draft = Some("hang");
    exchange(core, draft, Outcome::Cancelled).await;
    let follow = Some("follow");
    exchange(core, follow, Outcome::Cancelled).await;
    let failure = Some("failed submission");
    exchange(core, failure, Outcome::Failed).await;
    resume(&mut core.state).await;
    let again = Some("again");
    exchange(core, again, Outcome::Done).await;
    session::shutdown(&mut core.state).await.expect("shutdown");
}

pub async fn run(port: u16, case: Case) {
    let mut core = setup(port, case).await;
    match case {
        Case::Jobs => jobs(&mut core, false).await,
        Case::JobsRetirement => jobs(&mut core, true).await,
        Case::Workers => workers(&mut core, port).await,
    }
}
