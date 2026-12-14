use pank::{chat, context, extensions, orchestration, provider, session, sessions};
use std::{path, time};
use tokio::{fs, time as clock};

pub const WORKFLOW_TIMEOUT: time::Duration = time::Duration::from_secs(20);
const TOOL_START_TIMEOUT: time::Duration = time::Duration::from_secs(3);

#[derive(Clone, Copy)]
pub enum Case {
    Jobs,
    Workers,
}

struct Core {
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
    let directory = std::env::current_dir()
        .expect("workspace")
        .join("extensions");
    fs::create_dir(&directory).await.expect("extensions");
    let config = directory.join("config.scm");
    let handlers = directory.join("tools.scm");
    let instructions = directory.join("instructions.scm");
    let roles = match case {
        Case::Workers => {
            fs::create_dir_all("../.config/pank").await.expect("config");
            fs::write("../.config/pank/AGENTS.md", "fixture-global-pank")
                .await
                .expect("global");
            fs::write("AGENTS.md", "fixture-resumed")
                .await
                .expect("project");
            fs::write(
                &handlers,
                r#"(define (handle-tool name args) (if (equal? name "read") "custom read" #f))"#,
            )
            .await
            .expect("custom read");
            include_str!("../fixtures/roles.scm")
        }
        Case::Jobs => {
            fs::write("example.txt", "fixture-stage")
                .await
                .expect("file");
            include_str!("../fixtures/jobs.scm")
        }
    };
    fs::write(&config, roles).await.expect("role config");
    let sources = pank::config::Sources {
        config: Some(config),
        discover: true,
        files: std::collections::BTreeMap::new(),
    };
    pank::config::configure(sources).expect("sources");
    let mut settings =
        extensions::renderer(&directory, extensions::Extension::Config).expect("settings");
    extensions::initialize(&mut settings)
        .await
        .expect("initialize");
    let definitions = extensions::roles(&settings).expect("roles");
    let client = reqwest::Client::new();
    let local = Some(port);
    let parent = orchestration::parent(definitions, &client, local, &handlers, &instructions)
        .expect("parent");
    let provider = provider::parse(provider::BUNDLED).expect("provider");
    let root = path::PathBuf::from("../.config/pank/sessions");
    let project = format!("fixture-{port}");
    let profile = extensions::profile(&settings).expect("profile");
    let history = context::Conversation {
        instructions: pank::instructions::load(&profile, &instructions)
            .await
            .expect("instructions"),
        ..context::Conversation::default()
    };
    let mut state = session::new(root, project, history).expect("new");
    session::activate(&mut state).await.expect("activate");
    Core {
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
    let activity = session::activity(execution, false, true).await;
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
            session::Event::Job(message) => jobs.push(message),
            session::Event::WorkersChanged if draft == Some("bulk") && !released => {
                if worker_pair(execution, "interrupted-first", "interrupted-second").await {
                    signal("allow-close").await;
                    released = true;
                }
            }
            session::Event::Update(chat::Update::Text(delta)) => {
                text.push_str(&delta);
                match text.as_str() {
                    "notice ready" => {
                        let steering = "notice steering".to_owned();
                        session::steer(turn, steering).expect("notice steer");
                        signal("notice-steered").await;
                    }
                    "partial-parent" => {
                        let steering = "cancel steering".to_owned();
                        session::steer(turn, steering).expect("cancel steer");
                        return Outcome::Cancelled;
                    }
                    _ if text.ends_with("cancel notice") => return Outcome::Cancelled,
                    _ => {}
                }
            }
            session::Event::Update(_)
            | session::Event::WorkersChanged
            | session::Event::Progress(_) => {}
        }
    }
}

async fn exchange(core: &mut Core, draft: Option<&str>, expected: Outcome) -> Vec<String> {
    let mut jobs = Vec::new();
    let submitted = draft.map(str::to_owned);
    let (result, saved) = session::exchange(
        &mut core.state,
        submitted,
        async |state| {
            let history = Some(&mut state.conversation);
            let mut turn = session::start(&core.parent, &core.provider, history, &state.execution);
            if draft == Some("failed submission") {
                let steering = "failure steering".to_owned();
                session::steer(&mut turn, steering).expect("failure steer");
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
            let retained = session::close(turn, |_| {}).await;
            for message in retained {
                session::retain(state, &message);
            }
            Ok::<_, session::Error>(outcome)
        },
        |outcome| *outcome == Outcome::Done,
    )
    .await;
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
    session::replace(state, saved).await.expect("replace");
}

async fn histories() -> Vec<(String, String)> {
    let mut files = fs::read_dir("../.config/pank/subagents/rust")
        .await
        .expect("workers");
    let mut histories = Vec::new();
    while let Some(file) = files.next_entry().await.expect("transcript") {
        let path = file.path();
        let name = file.file_name().into_string().expect("file name");
        let history = fs::read_to_string(path).await.expect("history");
        histories.push((name, history));
    }
    histories
}

async fn workers(core: &mut Core, port: u16) {
    let draft = Some("delegate");
    exchange(core, draft, Outcome::Done).await;
    let directory = path::Path::new("extensions");
    let file = directory.join("provider.scm");
    let mut settings = extensions::settings(directory).expect("provider");
    fs::write(&file, "(define provider \"invalid\")")
        .await
        .expect("invalidate");
    extensions::refresh(&mut settings).await;
    assert!(extensions::error(&settings).is_some());
    signal("worker-release").await;
    notice(&mut core.state, "result-a").await;
    fs::remove_file(file).await.expect("restore");
    extensions::refresh(&mut settings).await;
    assert!(extensions::error(&settings).is_none());
    core.provider = extensions::active(&settings).clone();
    signal("draft-submitted").await;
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

async fn cancel_workers(core: &mut Core) {
    let draft = Some("bulk");
    exchange(core, draft, Outcome::Done).await;
    let execution = &mut core.state.execution;
    while !worker_pair(execution, "interrupted-esc-one", "interrupted-esc-two").await {
        session::poll(None, execution)
            .await
            .expect("worker replies");
    }
    session::stop_workers(execution);
    let verify = Some("verify");
    exchange(core, verify, Outcome::Done).await;
    session::shutdown(&mut core.state).await.expect("shutdown");
    let files = histories().await;
    for (id, label) in [
        ("1", "first"),
        ("2", "second"),
        ("3", "esc-one"),
        ("4", "esc-two"),
    ] {
        let suffix = format!("-{id}.json");
        let (_, history) = files
            .iter()
            .filter(|(name, _)| name.ends_with(&suffix))
            .max_by_key(|(name, _)| name)
            .expect("worker");
        let marker = format!("interrupted-{label}");
        assert_eq!(history.matches(&marker).count(), 1);
    }
}

async fn jobs(core: &mut Core) {
    let draft = Some("job probe");
    let mut notices = exchange(core, draft, Outcome::Done).await;
    let execution = &mut core.state.execution;
    while !notices
        .iter()
        .any(|message| message.contains("Batch 3 complete"))
    {
        if let session::Event::Job(message) = session::poll(None, execution).await.expect("job") {
            notices.push(message);
        }
    }
    assert!(
        notices
            .iter()
            .any(|message| message.contains("Job 1 [exit status: 0]"))
    );
    assert!(
        notices
            .iter()
            .any(|message| message.contains("Batch 3 complete: Job 3 [exit status: 1]"))
    );
    let activity = session::activity(execution, true, false).await;
    assert_eq!(activity.processes, 1);
    assert_eq!(activity.agents, 1);
    session::stop_jobs(execution).await;
    while session::activity(execution, false, false).await.processes > 0 {
        tokio::task::yield_now().await;
    }
    session::stop_workers(execution);
    job_commands(core).await;
}

async fn job_commands(core: &mut Core) {
    let execution = &mut core.state.execution;
    let agent = path::Path::new("extensions/agent.scm");
    let stopped = session::job_command(execution, agent, "jobs", "").await;
    assert!(
        stopped.contains("Job 2 ") && !stopped.contains("Job 2 [running"),
        "{stopped}"
    );
    assert!(stopped.contains("Job 1 [exit status: 0]"));
    let inspect = session::job_command(execution, agent, "job", "1").await;
    assert!(inspect.contains("\njob-output"));
    fs::write(
        agent,
        r#"(define (job-command route args) (job-launch "[\"sleep 60\"]" "single"))"#,
    )
    .await
    .expect("launch policy");
    session::job_command(execution, agent, "jobs", "").await;
    assert_eq!(
        session::activity(execution, false, false).await.processes,
        1
    );
    fs::remove_file(agent).await.expect("remove policy");
    resume(&mut core.state).await;
    let empty = session::job_command(&core.state.execution, agent, "jobs", "").await;
    assert!(empty.contains("No background jobs."));
    let fresh = context::Conversation::default();
    session::replace(&mut core.state, fresh)
        .await
        .expect("replace");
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
        Case::Jobs => jobs(&mut core).await,
        Case::Workers => workers(&mut core, port).await,
    }
}
