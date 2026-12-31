use crossterm::event;
use pank::{
    chat,
    operation::{self, Outcome},
    session, terminal, tool_log, ui,
};
use std::{sync, time};
use tokio::{fs, process};

const COMMAND_TIMEOUT: time::Duration = time::Duration::from_secs(60);

pub async fn commands(name: &str, resume: bool) {
    if std::env::var_os("PANK_UI_HOME").is_some() {
        let task = command_loop(resume);
        let pinned = Box::pin(task);
        tokio::time::timeout(COMMAND_TIMEOUT, pinned)
            .await
            .expect("local commands timed out");
        return;
    }
    let home = std::env::temp_dir().join(format!("pank-ui-{name}-{}", std::process::id()));
    fs::create_dir(&home).await.expect("home");
    let workspace = home.join("fixture");
    fs::create_dir(&workspace).await.expect("workspace");
    let binary = std::env::current_exe().expect("binary");
    let output = process::Command::new(binary)
        .args(["--exact", name, "--nocapture"])
        .env("HOME", &home)
        .env("PANK_UI_HOME", &home)
        .env_remove("PANK_CONFIG_DIR")
        .env_remove("PANK_EXTENSIONS_DIR")
        .env_remove("CODEX_HOME")
        .current_dir(workspace)
        .kill_on_drop(true)
        .output()
        .await
        .expect("run");
    fs::remove_dir_all(home).await.expect("cleanup");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

async fn command_loop(resume: bool) {
    let executable = env!("CARGO_BIN_EXE_pank").as_ref();
    pank::runtime::initialize(executable);
    fs::create_dir(".codex").await.expect("rules");
    fs::write(".codex/AGENTS.md", "fixture-project-codex")
        .await
        .expect("project");
    fs::create_dir("extensions").await.expect("extensions");
    if resume {
        let root = std::path::Path::new("../.config/pank/sessions");
        let saved = pank::context::Conversation {
            history: vec![
                serde_json::json!({"role":"user","content":"first"}),
                serde_json::json!({"role":"assistant","content":"alpha"}),
            ],
            ..pank::context::Conversation::default()
        };
        pank::sessions::save(root, "fixture-0", "1", &saved)
            .await
            .expect("checkpoint");
        let commands = [
            ("/omit 1", "Omitted turn 1"),
            ("/sessions", "(1 turn)"),
            ("/clw", "codex/gpt-6.3-astra:medium"),
            ("/continue", " alpha"),
            ("/context", "Context: 0 of 1 turns active"),
            ("/restore 1", "Restored turn 1"),
        ];
        run_commands(&commands, true).await;
        return;
    }
    let source = pank_gleam::contracts::context::SOURCE
        .replace(r#""new", _ -> c.Reset"#, r#""new", _ -> c.Skip"#);
    fs::write("extensions/context.gleam", source)
        .await
        .expect("invalid handoff");
    let override_source = include_str!("../../extensions/src/agent.gleam")
        .replace("command(route, args)", r#"message("live jobs")"#);
    fs::write("extensions/agent.gleam", override_source)
        .await
        .expect("job command");
    let commands = [
        ("/help", "Sessions: /clear  /clw  /continue  /new"),
        ("/instructions", "fixture/.codex/AGENTS.md"),
        (
            "/ui-debug show woodpecker.running",
            "#42 \u{b7} main \u{b7} abcdef0 \u{b7} Running",
        ),
        ("/new", "expected a workflow decision"),
        ("/jobs", "live jobs"),
        ("/context", "0 of 0 turns active"),
    ];
    run_commands(&commands, false).await;
}

fn append_response(screen: &mut terminal::Screen, text: &str) {
    let value = text.to_owned();
    for update in [
        chat::Update::MessageStart,
        chat::Update::MessageUpdate(value),
        chat::Update::MessageEnd,
    ] {
        let event = session::Event::Update(update);
        let message = ui::Message::Agent(event);
        terminal::update(screen, message);
    }
}

fn opening(resume: bool) -> pank::sessions::Opening {
    if resume {
        pank::sessions::Opening::Latest
    } else {
        pank::sessions::Opening::Fresh
    }
}

fn record_frame(history: &mut String, text: &str) {
    let rows = text
        .lines()
        .map(str::trim)
        .filter(|row| !row.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    if history.len() >= 16 * 1024 {
        history.clear();
    }
    if !history.ends_with(&rows) {
        history.push('\n');
        history.push_str(&rows);
    }
}

fn command_events(command: &str) -> Vec<event::Event> {
    let mut keys = if command == "/help" {
        command
            .chars()
            .map(event::KeyCode::Char)
            .map(super::press)
            .collect()
    } else {
        vec![super::paste(command)]
    };
    let enter = super::press(event::KeyCode::Enter);
    keys.push(enter);
    keys
}

fn verify_replies(text: &str, replies: &[String]) {
    let mut lines = text.lines().map(str::trim);
    for reply in replies {
        assert!(lines.any(|line| line == reply), "{text}");
    }
}

fn verify_session_command(command: &str, text: &str) {
    if command == "/sessions" {
        assert!(
            text.split("/resume ")
                .skip(1)
                .any(|line| line.starts_with(|digit: char| digit.is_ascii_digit()))
        );
    }
    if command == "/restore 1" {
        assert!(text.contains("codex/gpt-6.3-astra:medium"));
    }
}

async fn run_commands(commands: &[(&str, &str)], resume: bool) {
    let (keys, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    let mut stream = futures_util::stream::poll_fn(|cx| receiver.poll_recv(cx));
    let mut submitted = false;
    let mut display = super::display(160, 60);
    let mut verified: usize = 0;
    let mut discovery = tokio::time::Instant::now();
    let mut initialized = false;
    let mut replies = vec!["feedback-continuity".to_owned()];
    let mut last = String::new();
    let mut advance = |text: &str, screen: &mut terminal::Screen| {
        if !resume && !initialized {
            if !text.contains("woodpecker.running") {
                record_frame(&mut last, text);
                let now = tokio::time::Instant::now();
                if now >= discovery {
                    for key in command_events("/ui-debug list") {
                        let input = Ok(key);
                        keys.send(input).expect("scenario discovery");
                    }
                    discovery = now + time::Duration::from_millis(100);
                }
                return;
            }
            append_response(screen, "feedback-continuity");
            initialized = true;
        }
        if matches!(commands.get(verified), Some(("/context", _)))
            && text.contains("Loading sessions\u{2026}")
        {
            return;
        }
        if !resume && submitted && !text.contains("turns active") {
            verify_replies(text, &replies);
        }
        if verified == commands.len() {
            return;
        }
        record_frame(&mut last, text);
        if submitted && let Some((command, expected)) = commands.get(verified) {
            if !text.contains(expected) || text.contains(command) && *command == "/clw" {
                return;
            }
            verify_session_command(command, text);
            if !resume {
                let reply = format!("reply-{verified}");
                append_response(screen, &reply);
                replies.push(reply);
            }
            verified += 1;
        }
        let send = |key| {
            let input = Ok(key);
            keys.send(input).expect("command input");
        };
        if let Some((command, _)) = commands.get(verified) {
            if text.contains("turns active") {
                let escape = super::press(event::KeyCode::Esc);
                send(escape);
            }
            for key in command_events(command) {
                send(key);
            }
            submitted = true;
        } else {
            for _ in 0_u8..2 {
                let exit = super::ctrl('c');
                send(exit);
            }
        }
    };
    let mut render = |screen: &mut terminal::Screen, loading: bool| {
        terminal::draw(&mut display, screen, loading)?;
        if !loading {
            let text = super::frame(&display);
            advance(&text, screen);
        }
        Ok(())
    };
    let directory = std::env::current_dir().expect("cwd").join("extensions");
    let source = Some(directory);
    let local = Some(0);
    let opening = opening(resume);
    let executable = env!("CARGO_BIN_EXE_pank").as_ref();
    let task = terminal::drive(
        executable,
        &mut stream,
        &mut render,
        local,
        source,
        &opening,
    );
    let limit = time::Duration::from_secs(30);
    let pinned = Box::pin(task);
    let result = tokio::time::timeout(limit, pinned).await;
    assert!(result.is_ok(), "command {verified}: {last}");
    result.expect("deadline").expect("UI");
    assert_eq!(verified, commands.len());
}

fn activity(
    view: &mut super::View,
    agents: usize,
    processes: usize,
    worker_jobs: usize,
    workers: Vec<tool_log::Snapshot>,
) {
    let running = operation::start();
    let start = operation::start();
    let succeeded = operation::settle(start, Outcome::Success);
    let failing = operation::start();
    let failed = operation::settle(failing, Outcome::Error);
    let calls = [("1", succeeded), ("2", running), ("3", failed)]
        .into_iter()
        .map(|(call, state)| {
            let operations = operation::Operations::from([(0, state)]);
            (call.to_owned(), operations)
        })
        .collect::<operation::Calls>();
    let jobs = sync::Arc::new(calls);
    let snapshot = session::Activity {
        agents,
        jobs,
        processes,
        worker_calls: Vec::new(),
        worker_jobs,
        worker_tools: 0,
        workers,
    };
    let message = ui::Message::Activity(snapshot);
    terminal::update(&mut view.screen, message);
}

fn worker(id: u8, role: &str, assignment: &str, output: &str, state: &str) -> tool_log::Snapshot {
    let mut history = tool_log::History::default();
    let mut tokens: Option<u32> = None;
    if role == "review" && state == "ready" {
        tokens = Some(300_000);
        let range: std::ops::RangeInclusive<u8> = 1..=11;
        for index in range {
            let path = format!("review-probe-{index:02}");
            let arguments = serde_json::json!({"path":path}).to_string();
            let label = "read: tools.gleam".to_owned();
            let call = index.to_string();
            let started = call.clone();
            tool_log::start(&mut history, started, label, arguments);
            let result = "custom read".to_owned();
            tool_log::finish(&mut history, &call, result);
        }
    }
    let worker_state = match state {
        "running" => pank_gleam::contracts::chat::WorkerState::Running,
        "settling" => pank_gleam::contracts::chat::WorkerState::Settling,
        "ready" => pank_gleam::contracts::chat::WorkerState::Ready,
        "failed" => pank_gleam::contracts::chat::WorkerState::Failed,
        "save_failed" => pank_gleam::contracts::chat::WorkerState::SaveFailed,
        _ => pank_gleam::contracts::chat::WorkerState::Closed,
    };
    tool_log::Snapshot {
        revision: None,
        cwd: None,
        id: id.to_string(),
        message: assignment.to_owned(),
        model: format!("{role}-model"),
        output: output.to_owned(),
        role: role.to_owned(),
        session: None,
        settlement: None,
        state: worker_state,
        tokens,
        tools: sync::Arc::new(history),
        window: std::num::NonZeroU32::new(400_000).expect("window"),
    }
}

pub async fn workers() {
    let mut view = super::view().await;
    let draft = super::paste("draft");
    super::input(&mut view, draft);
    let running = vec![
        worker(1, "builder", "task-a", "interrupted-first", "running"),
        worker(2, "review", "task-b", "interrupted-second", "running"),
    ];
    activity(&mut view, 2, 0, 3, running);
    let status = super::draw(&mut view);
    assert!(
        status.contains("Agents: 2") && status.contains("Cache: ?"),
        "{status}"
    );
    let roster = super::shortcut(&mut view, '2');
    assert!(
        roster.contains("builder-model")
            && roster.contains("review-model")
            && !roster.contains("task-b")
    );
    let expanded = super::shortcut(&mut view, 'o');
    for text in ["task-b", "interrupted-first", "interrupted-second"] {
        assert!(expanded.contains(text));
    }
    assert!(!super::shortcut(&mut view, '1').contains("task-b"));
    assert!(super::shortcut(&mut view, '2').contains("task-b"));
    assert!(super::escape(&mut view).1.contains("\u{2502} draft "));
    let settled = vec![
        worker(1, "builder", "task-a", "result-a", "ready"),
        worker(2, "review", "task-b", "result-b", "ready"),
    ];
    activity(&mut view, 0, 0, 0, settled);
    let full = super::shortcut(&mut view, '2');
    for text in [
        "reported (check /subagents)",
        "result-b",
        "Context: 25% remaining",
    ] {
        assert!(full.contains(text), "{full}");
    }
    let recent = super::shortcut(&mut view, 'o');
    let calls = recent
        .split_whitespace()
        .filter(|word| word.starts_with("review-probe-"))
        .collect::<Vec<_>>();
    let ids: std::ops::RangeInclusive<u8> = 2..=11;
    let expected = ids
        .rev()
        .map(|id| format!("review-probe-{id:02}"))
        .collect::<Vec<_>>();
    assert_eq!(calls, expected);
    assert!(
        recent.find("review-model").expect("worker")
            < recent.find("review-probe-11").expect("latest")
    );
    super::escape(&mut view);
    let empty = Vec::new();
    activity(&mut view, 2, 0, 0, empty);
    assert!(
        super::escape(&mut view)
            .1
            .contains("Press Esc again to stop all subagents (2)")
    );
    assert!(matches!(
        super::escape(&mut view).0,
        ui::Effect::StopWorkers
    ));
    let stopped = Vec::new();
    activity(&mut view, 0, 0, 0, stopped);
    assert!(!super::draw(&mut view).contains("Agents:"));
}

pub async fn jobs() {
    let root = std::env::temp_dir().join(format!("pank-job-views-{}", std::process::id()));
    fs::create_dir(&root).await.expect("extension directory");
    let executable = env!("CARGO_BIN_EXE_pank").as_ref();
    let screen = terminal::new_screen(executable, &root, None)
        .await
        .expect("screen");
    let display = super::display(160, 36);
    let mut view = super::View { display, screen };
    super::draw(&mut view);
    let status = root.join("statusline.gleam");
    fs::write(status, include_str!("../../examples/plan/statusline.gleam"))
        .await
        .expect("personal status");
    reload(&mut view, "Process:").await;
    let empty = Vec::new();
    activity(&mut view, 1, 1, 2, empty);
    let draft = super::paste("draft");
    super::input(&mut view, draft);
    for (id, command) in [
        (1_u8, "printf job-output"),
        (2, "sleep 60"),
        (3, "sleep 0.3; exit 1"),
    ] {
        let args = serde_json::json!({"commands":[{"command":command}]});
        let call = id.to_string();
        let started = chat::Update::Started {
            call: call.clone(),
            name: "background_start".to_owned(),
            arguments: args.to_string(),
        };
        super::update(&mut view, started);
        let active = super::draw(&mut view);
        assert!(active.contains("Process: 3"), "{active}");
        let output = format!(
            "Background job {id}\n\n1. Started \u{2014} {command}\n\nPank resumes you when the job finishes, a command fails or interactive output needs attention. Continue other work or end your turn. Do not sleep or poll."
        );
        let finished = chat::Update::Finished { call, output };
        super::update(&mut view, finished);
    }
    for detail in ["Background job 1 finished", "Background job 3 finished"] {
        let text = detail.to_owned();
        let notice = ui::Message::ToolNotice(text);
        terminal::update(&mut view.screen, notice);
    }
    let log = super::draw(&mut view);
    assert!(log.contains("Process: 3"));
    job_cards(&mut view, &root).await;
    fs::remove_dir_all(root).await.expect("cleanup");
}

async fn job_cards(view: &mut super::View, root: &std::path::Path) {
    for key in ['1', 'o'] {
        let tools = super::shortcut(view, key);
        for text in [
            "Tools \u{b7} Main",
            "Background job 1 finished",
            "Background job 3 finished",
            "\u{2717} bash  sleep 0.3; exit 1  0ms",
            "\u{25cf} bash  sleep 60  ",
            "\u{2713} bash  printf job-output  0ms",
        ] {
            assert!(tools.contains(text), "{tools}");
        }
        assert_eq!(tools.matches("background_start").count(), 3, "{tools}");
        assert!(!tools.contains("1. Started"), "{tools}");
    }
    let layout = root.join("tool_view.gleam");
    fs::write(&layout, include_str!("../fixtures/tool_view.gleam"))
        .await
        .expect("tool layout");
    let custom = reload(view, "Live layout / background").await;
    assert!(
        custom.contains("background_start / error")
            && custom.contains("background_start / running")
            && custom.contains("(define live 1)")
    );
    fs::remove_file(layout).await.expect("remove layout");
    reload(view, "\u{25cf} bash  sleep 60").await;
    let chat = super::escape(view).1;
    assert!(
        !chat.contains("job_complete")
            && chat.contains("\u{2502} draft ")
            && chat.contains("Process: 3")
    );
    let hint = "Press Esc again to stop background jobs";
    assert!(super::escape(view).1.contains(hint));
    terminal::update(&mut view.screen, ui::Message::StopExpired);
    let expired = super::draw(view);
    assert!(!expired.contains(hint));
    assert!(super::escape(view).1.contains(hint));
    let (effect, next_hint) = super::escape(view);
    assert!(matches!(effect, ui::Effect::StopJobs));
    assert!(next_hint.contains("Press Esc again to stop all subagents (1)"));
    assert!(matches!(super::escape(view).0, ui::Effect::StopWorkers));
    let empty = Vec::new();
    activity(view, 0, 0, 0, empty);
    let idle = super::draw(view);
    let (_, count) = idle.split_once("Process:").expect("process field");
    assert!(count.trim_start().starts_with("Agents:"), "{idle}");
    let reset = ui::Message::Reset;
    terminal::update(&mut view.screen, reset);
    let items = [
        serde_json::json!({"type":"function_call","name":"background_start","arguments":"{\"commands\":[{\"command\":\"printf job-output\"}]}","call_id":"job"}),
        serde_json::json!({"type":"function_call_output","call_id":"job","output":"Background job 1\n\n1. Started \u{2014} printf job-output\n\nPank resumes you when the job finishes, a command fails or interactive output needs attention. Continue other work or end your turn. Do not sleep or poll."}),
    ];
    let history = ui::Message::ToolHistory(&items);
    terminal::update(&mut view.screen, history);
    super::shortcut(view, '1');
    let unrecorded = super::shortcut(view, 'o');
    assert!(
        unrecorded.contains("\u{25cb} bash  printf job-output"),
        "{unrecorded}"
    );
    assert!(!unrecorded.contains("Background job 1"), "{unrecorded}");
    let running = operation::start();
    let settled = operation::settle(running, Outcome::Success);
    let operations = operation::Operations::from([(0, settled)]);
    let calls = operation::Calls::from([("job".to_owned(), operations)]);
    let recorded = ui::Message::ToolOperations(&calls);
    terminal::update(&mut view.screen, recorded);
    assert!(super::draw(view).contains("\u{2713} bash  printf job-output"));
    super::escape(view);
}

pub async fn reload(view: &mut super::View, expected: &str) -> String {
    let more = |text: &str| {
        text.split_once("  Alt+PgUp/PgDn or wheel")
            .and_then(|(label, _)| label.rsplit_once("\u{2193} "))
            .is_some_and(|(_, below)| below != "0")
    };
    let mut previous = String::new();
    loop {
        let frame = settle(view, |text| {
            !text.contains("Press Esc again")
                && (text.contains(expected) || text != previous && more(text))
        })
        .await;
        if frame.contains(expected) {
            return frame;
        }
        previous = frame;
        let page = super::key(event::KeyCode::PageDown, event::KeyModifiers::ALT);
        let message = terminal::translate(&mut view.screen, page).expect("scroll notifications");
        terminal::update(&mut view.screen, message);
    }
}

pub async fn settle(view: &mut super::View, ready: impl Fn(&str) -> bool + Send + Sync) -> String {
    let mut last_frame = String::new();
    let next = async {
        let mut keys = futures_util::stream::pending();
        let mut execution = session::execution(false);
        let quiet = time::Duration::from_millis(20);
        loop {
            last_frame = super::draw_frame(view);
            let input = terminal::input(&mut keys, &mut view.screen, &mut execution, None);
            let message = if ready(&last_frame) {
                let Ok(message) = tokio::time::timeout(quiet, input).await else {
                    return;
                };
                message
            } else {
                input.await
            };
            let message = message.expect("UI input");
            terminal::update(&mut view.screen, message);
        }
    };
    let result = tokio::time::timeout(COMMAND_TIMEOUT, next).await;
    assert!(result.is_ok(), "renderer did not settle:\n{last_frame}");
    last_frame
}
