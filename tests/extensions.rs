#[path = "utils/delegation.rs"]
mod delegation;

#[path = "utils/experiments.rs"]
mod experiments;

use pank::terminal;
use std::{env, path, process::Output, time::Duration};
use tokio::{
    fs,
    io::{self, AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _},
    net, process,
};

const CONFIG: &str = r#"import pank/config as c
pub fn settings() {
  let builder = c.subagent("builder", "Build fixture", c.preset("codex/gpt-6.3-astra:medium"), ["read", "shout"])
  c.Settings(..c.defaults(), system_prompt: "Main fixture", load_agents_md: c.NoAgentsMd,
    subagents: [c.Subagent(..builder, load_agents_md: c.NoAgentsMd)])
}"#;

const GUIDANCE: &str = "Never display credentials.\nCompacting context or changing turn selection invalidates the cached prefix from the first change. Prefer appending normally; check context_status before using context_refresh when accumulated tool history is no longer useful.";

const NAMED: &str = r#"import pank/config as c
fn role(name, prompt, level, tools) {
  let model = c.Preset("codex/gpt-6.3-astra", [c.Effort(level), c.Fast(True)])
  c.subagent(name, prompt, model, tools)
}
pub fn settings() {
  c.Settings(..c.defaults(), system_prompt: "parent only",
    models: [c.Preset("codex/gpt-6.3-astra", [c.Effort("medium"), c.Fast(False)])],
    subagents: [
      role("worker", "build only", "high", ["read", "edit", "write", "background"]),
      role("reviewer", "review only", "low", ["read", "background"]),
    ])
}"#;

const SHOUT: &str = include_str!("fixtures/shout.gleam");

const STATUS: &str = r#"import pank/status as s
pub fn render(data: s.Status) -> s.Rows { [[s.Remaining(data.phase, "")]] }"#;

struct Fixture {
    cwd: path::PathBuf,
    root: path::PathBuf,
    server: net::TcpListener,
}

fn select_role(settings: &str, name: &str) -> String {
    let field = format!(r#"role: c.Present("{name}"), subagents:"#);
    settings.replace("subagents:", &field)
}

async fn fixture(name: &str, extensions: &[(&str, &str)]) -> Fixture {
    let server = net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let id = std::process::id();
    let root = env::temp_dir().join(format!("pank-extensions-{name}-{id}"));
    let listeners = root.join("listeners");
    fs::create_dir_all(listeners).await.expect("listeners");
    fs::create_dir_all(&root).await.expect("directory");
    let plan = root.join("PLAN.md");
    fs::write(plan, "## Phase 1: Build\n## Phase 5: Review")
        .await
        .expect("plan");
    for (file, source) in extensions.iter().chain(&[("config.gleam", CONFIG)]) {
        let path = root.join(file);
        fs::write(path, source).await.expect("extension");
    }
    Fixture {
        cwd: root.clone(),
        root,
        server,
    }
}

fn port(fixture: &Fixture) -> String {
    let address = fixture.server.local_addr().expect("address");
    address.port().to_string()
}

async fn capture(server: &net::TcpListener) -> (net::TcpStream, serde_json::Value) {
    loop {
        let (socket, _) = server.accept().await.expect("request");
        let mut reader = io::BufReader::new(socket);
        let mut headers = String::new();
        while !headers.ends_with("\r\n\r\n") {
            assert_ne!(reader.read_line(&mut headers).await.expect("headers"), 0);
        }
        let Some(length) = headers
            .lines()
            .find_map(|line| line.strip_prefix("content-length: "))
        else {
            let missing = b"HTTP/1.1 404 Missing\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            let mut status = reader.into_inner();
            status.write_all(missing).await.expect("status");
            continue;
        };
        let size = length.parse::<usize>().expect("bytes");
        let mut body = vec![0; size];
        reader.read_exact(&mut body).await.expect("body");
        let request = serde_json::from_slice(&body).expect("request JSON");
        return (reader.into_inner(), request);
    }
}

async fn respond(mut socket: net::TcpStream, output: &[serde_json::Value], tokens: u32) {
    let done = serde_json::json!({"type":"response.completed","response":{
        "output":output,"usage":{"input_tokens":tokens}}});
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {done}\n\n"
    );
    let bytes = response.as_bytes();
    socket.write_all(bytes).await.expect("response");
}

fn call(name: &str, id: &str, arguments: &serde_json::Value) -> serde_json::Value {
    serde_json::json!({"type":"function_call","name":name,"call_id":id,"arguments":arguments.to_string()})
}

fn reply(text: &str) -> serde_json::Value {
    serde_json::json!({"role":"assistant","content":text})
}

fn last(request: &serde_json::Value) -> String {
    let input = request.get("input").and_then(serde_json::Value::as_array);
    input.expect("input").last().expect("message").to_string()
}

async fn serve(server: &net::TcpListener) {
    loop {
        let (socket, request) = capture(server).await;
        let message = last(&request);
        let output = if message.contains("delegate") {
            let arguments = serde_json::json!({"role":"builder","phase":1_u8});
            call("subagents_spawn", "spawn", &arguments)
        } else if message.contains("hello")
            || message.contains("Phase 5")
            || message.contains("Phase 1")
        {
            let arguments = serde_json::json!({"text":"loud"});
            call("shout", "shout", &arguments)
        } else if message.contains("(builder) started.") {
            reply("waiting")
        } else {
            assert!(
                message.contains("LOUD!") || message.contains("(builder):"),
                "{message}"
            );
            reply("finished")
        };
        respond(socket, &[output], 100).await;
    }
}

async fn headless(fixture: &Fixture, prompt: &str) -> Output {
    cli(fixture, &["-p", prompt]).await
}

async fn cli(fixture: &Fixture, args: &[&str]) -> Output {
    let port = port(fixture);
    process::Command::new(env!("CARGO_BIN_EXE_pank"))
        .kill_on_drop(true)
        .env("HOME", &fixture.root)
        .env("PANK_CONFIG_DIR", &fixture.root)
        .env_remove("PANK_EXTENSIONS_DIR")
        .current_dir(&fixture.cwd)
        .args(["--local-port", &port])
        .args(args)
        .output()
        .await
        .expect("process")
}

async fn terminal(fixture: &Fixture) -> Output {
    let program = env::current_exe().expect("test binary");
    let port = port(fixture);
    process::Command::new(program)
        .kill_on_drop(true)
        .env("HOME", &fixture.root)
        .env("PANK_CONFIG_DIR", &fixture.root)
        .env("PANK_TERMINAL_PORT", port)
        .env_remove("HC_TERMINAL_ID")
        .current_dir(&fixture.cwd)
        .args(["--exact", "terminal_session", "--nocapture"])
        .output()
        .await
        .expect("terminal")
}

async fn bounded<T>(server: impl Future<Output = ()>, task: impl Future<Output = T>) -> T {
    let limit = Duration::from_secs(30);
    let run = async {
        tokio::select! {
            result = task => result,
            () = server => panic!("server stopped"),
        }
    };
    tokio::time::timeout(limit, run).await.expect("deadline")
}

fn success(output: &Output) {
    let errors = String::from_utf8_lossy(&output.stderr);
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{text}{errors}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn terminal_session() {
    let Some(port) = pank::config::variable("PANK_TERMINAL_PORT") else {
        return;
    };
    let (keys, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    let mut stream = futures_util::stream::poll_fn(|cx| receiver.poll_recv(cx));
    let send = |event| {
        let input = Ok(event);
        keys.send(input).expect("input");
    };
    let press = |code, modifiers| {
        let key = crossterm::event::KeyEvent::new(code, modifiers);
        crossterm::event::Event::Key(key)
    };
    let message = "Phase 5".to_owned();
    let paste = crossterm::event::Event::Paste(message);
    let enter = press(
        crossterm::event::KeyCode::Enter,
        crossterm::event::KeyModifiers::NONE,
    );
    send(paste);
    send(enter);
    let backend = ratatui::backend::TestBackend::new(120, 30);
    let mut display = ratatui::Terminal::new(backend).expect("display");
    let mut exiting = false;
    let mut render = |screen: &mut terminal::Screen, loading: bool| {
        terminal::draw(&mut display, screen, loading)?;
        let text = display.backend().to_string();
        if !exiting
            && (text.contains("finished") || text.contains("missing_tool"))
            && text.contains("idle")
        {
            exiting = true;
            for _ in 0_u8..2 {
                let key = crossterm::event::KeyCode::Char('c');
                let exit = press(key, crossterm::event::KeyModifiers::CONTROL);
                send(exit);
            }
        }
        Ok(())
    };
    let text = port.to_str().expect("port text");
    let number = text.parse().expect("port");
    let local = Some(number);
    let executable = env!("CARGO_BIN_EXE_pank").as_ref();
    pank::runtime::initialize(executable);
    let task = terminal::drive(
        executable,
        &mut stream,
        &mut render,
        local,
        None,
        &pank::sessions::Opening::Fresh,
    );
    Box::pin(task).await.expect("terminal");
}

#[tokio::test]
async fn sessions_run_registered_tools_during_turns() {
    let sources = [
        ("listeners/shout.gleam", SHOUT),
        ("statusline.gleam", STATUS),
    ];
    let fixture = fixture("trace", &sources).await;
    let server = serve(&fixture.server);
    let run = async {
        let output = headless(&fixture, "hello").await;
        success(&output);
        let delegated = headless(&fixture, "delegate").await;
        success(&delegated);
        let interaction = terminal(&fixture).await;
        success(&interaction);
    };
    bounded(server, run).await;
    fs::remove_dir_all(&fixture.root).await.expect("cleanup");
}

#[tokio::test]
async fn handlers_run_independently_and_steer_the_session() {
    let steer = r#"import pank/listener as l
pub fn scenarios() { [l.scenario("turn", l.TurnStarted(l.User), [])] }
pub fn register() { l.Registered(False, [l.Turns]) }
pub fn update(sent: Bool, event: l.Event, _: l.Text) {
  case sent, event {
    False, l.TurnStarted(_) -> l.Updated(True, [l.Steer("change course")])
    _, _ -> l.Updated(sent, [])
  }
}"#;
    let notice = r#"import pank/listener as l
pub fn scenarios() { [l.scenario("turn", l.TurnStarted(l.User), [])] }
pub fn register() { l.Registered("", [l.Turns]) }
pub fn update(state: String, event: l.Event, _: l.Text) {
  case event {
    l.TurnStarted(_) -> l.Updated(state, [l.Notice("heard turn")])
    _ -> l.Updated(state, [])
  }
}"#;
    let fixture = fixture(
        "steer",
        &[
            ("listeners/broken.gleam", "broken handler"),
            ("listeners/steer.gleam", steer),
            ("listeners/notice.gleam", notice),
        ],
    )
    .await;
    let mut steered = false;
    let provider = async {
        let (first, _) = capture(&fixture.server).await;
        respond(first, &[reply("first")], 100).await;
        let (second, request) = capture(&fixture.server).await;
        assert!(last(&request).contains("change course"));
        steered = true;
        respond(second, &[reply("second")], 100).await;
        std::future::pending::<()>().await;
    };
    let process = headless(&fixture, "hello");
    let output = bounded(provider, process).await;
    success(&output);
    assert!(steered, "missing steered request");
    let notices = String::from_utf8_lossy(&output.stderr);
    for text in ["broken", "heard turn"] {
        assert!(notices.contains(text), "{text}: {notices}");
    }
    fs::remove_dir_all(&fixture.root).await.expect("cleanup");
}

#[tokio::test]
async fn context_refresh_enforces_the_configured_minimum_and_takes_no_arguments() {
    let fixture = fixture("compaction", &[]).await;
    let config = CONFIG.replace("subagents:", "refresh_min_tokens: 321, subagents:");
    let path = fixture.root.join("config.gleam");
    fs::write(path, config).await.expect("configure minimum");
    let provider = async {
        let (first, body) = capture(&fixture.server).await;
        assert!(
            body.to_string()
                .contains("Only available above 321 input tokens")
        );
        let empty = serde_json::json!({});
        let low = call("context_refresh", "low", &empty);
        respond(first, &[low], 321).await;
        let (second, denied) = capture(&fixture.server).await;
        assert!(last(&denied).contains("above 321 input tokens"));
        let args = serde_json::json!({"note":"discard this fact"});
        let invalid = call("context_refresh", "invalid", &args);
        respond(second, &[invalid], 322).await;
        let (third, rejected) = capture(&fixture.server).await;
        assert!(last(&rejected).contains("takes no arguments"));
        let refresh = call("context_refresh", "refresh", &empty);
        respond(third, &[refresh], 322).await;
        let (fourth, continued) = capture(&fixture.server).await;
        let restored = continued.to_string();
        assert!(!restored.contains("discard this fact"));
        assert!(restored.contains("Continue the"));
        respond(fourth, &[reply("continued")], 100).await;
        std::future::pending::<()>().await;
    };
    let process = headless(&fixture, "hello");
    let output = bounded(provider, process).await;
    success(&output);
    fs::remove_dir_all(&fixture.root).await.expect("cleanup");
}

fn event_fixture() -> (
    pank::events::Emitter,
    tokio::sync::mpsc::UnboundedReceiver<pank::events::Command>,
) {
    use pank::events;
    let (commands, receiver) = tokio::sync::mpsc::unbounded_channel();
    let (notices, _) = tokio::sync::mpsc::unbounded_channel();
    let directory = std::path::Path::new("missing-listeners");
    let evaluator = pank_gleam::session(directory, |_| {
        let error = std::io::Error::other("unexpected listener");
        Err(error)
    });
    let bus = events::channel(directory, &evaluator, commands, notices);
    let queue = pank::steering::Steering::default();
    let agent = "main".to_owned();
    let session = "test".to_owned();
    let connected = Some(bus);
    let emitter = events::emitter(connected, agent, session, queue);
    (emitter, receiver)
}

#[tokio::test]
async fn compaction_reports_each_trigger_and_outcome() {
    use pank::events;
    let (emitter, mut receiver) = event_fixture();
    let attempt = std::future::pending::<Result<(), &str>>();
    let cancelled = tokio::select! {
        biased;
        _ = events::compaction(&emitter, events::Trigger::Manual, None, attempt) => false,
        () = std::future::ready(()) => true,
    };
    assert!(cancelled);
    let rejected = async { Err("oversized") };
    let tokens = Some(100);
    let result = events::compaction(&emitter, events::Trigger::Budget, tokens, rejected).await;
    assert_eq!(result, Err("oversized"));
    for (trigger, reason, error) in [
        ("manual", "cancelled", None),
        ("budget", "error", Some("oversized")),
    ] {
        let event = match receiver.try_recv().expect("outcome") {
            events::Command::Event(event) => Some(event),
            events::Command::Call { .. }
            | events::Command::Settle(_)
            | events::Command::Tools { .. } => None,
        }
        .expect("compaction event");
        let field = |key: &str| event.payload.get(key).and_then(serde_json::Value::as_str);
        assert_eq!(event.name, "session_compact_failed");
        assert_eq!(field("trigger"), Some(trigger));
        assert_eq!(field("reason"), Some(reason));
        assert_eq!(field("error"), error);
    }
    let completed = async { Ok::<(), &str>(()) };
    events::compaction(&emitter, events::Trigger::Agent, None, completed)
        .await
        .expect("compact");
    let command = receiver.try_recv().expect("completion");
    assert!(
        matches!(command,events::Command::Event(event) if event.name=="session_compact" && event.payload.get("trigger").and_then(serde_json::Value::as_str)==Some("agent"))
    );
    assert!(receiver.is_empty());
}

#[tokio::test]
async fn handlers_cancel_the_running_turn() {
    use pank::events;
    let (emitter, mut receiver) = event_fixture();
    let turn = events::begin_turn(&emitter, events::TurnOrigin::User);
    let command = receiver.try_recv().expect("turn start");
    if let events::Command::Event(event) = command {
        events::apply(&event, events::Action::Cancel);
    }
    let cancellation = events::cancelled(&emitter);
    let deadline = Duration::from_secs(1);
    tokio::time::timeout(deadline, cancellation)
        .await
        .expect("cancelled");
    drop(turn);
    let ended = receiver.try_recv().expect("turn end");
    assert!(
        matches!(ended,events::Command::Event(event) if event.name=="turn_end" && event.payload.get("outcome").and_then(serde_json::Value::as_str)==Some("cancelled"))
    );
}

fn tool_names(body: &serde_json::Value) -> std::collections::BTreeSet<&str> {
    body.get("tools")
        .and_then(serde_json::Value::as_array)
        .expect("tools")
        .iter()
        .map(|tool| {
            tool.get("name")
                .and_then(serde_json::Value::as_str)
                .expect("tool name")
        })
        .collect()
}
async fn role_request(
    fixture: &Fixture,
    name: &str,
    run: impl Future<Output = Output>,
) -> serde_json::Value {
    let mut captured = Vec::<serde_json::Value>::new();
    let mut continued = false;
    let server = async {
        loop {
            let (socket, body) = capture(&fixture.server).await;
            let message = last(&body);
            let response = if message.contains("delegate") {
                let args = serde_json::json!({"role":name,"phase":5_u8});
                call("subagents_spawn", "spawn", &args)
            } else if message.contains("Current runtime state supersedes earlier reports")
                || (message.contains("function_call_output") && message.contains("rules"))
            {
                let input = body.get("input").expect("input").to_string();
                assert_eq!(input.matches("Phase 5").count(), 1, "{input}");
                assert_eq!(
                    input.contains("function_call"),
                    name == "reviewer",
                    "{input}"
                );
                assert_eq!(message.contains("Resume your assignment"), name == "worker");
                let before = captured.first().expect("initial request");
                assert_eq!(body.get("tools"), before.get("tools"));
                let tools = tool_names(&body);
                assert!(!tools.iter().any(|tool| tool.starts_with("sessions_") || tool.starts_with("subagents_")));
                continued = true;
                reply("finished")
            } else if message.contains("Phase 5") {
                captured.push(serde_json::json!({
                    "model":body.get("model"), "reasoning":body.get("reasoning"),
                    "tier":body.get("service_tier"), "instructions":body.get("instructions"),
                    "tools":body.get("tools"), "input":body.get("input")
                }));
                let args = serde_json::json!({"path":"AGENTS.md"});
                let read = call("read", "rules", &args);
                respond(socket, &[read], 272_000).await;
                continue;
            } else {
                reply("finished")
            };
            respond(socket, &[response], 100).await;
        }
    };
    let output = bounded(server, run).await;
    success(&output);
    assert!(continued, "missing continuation for {name}");
    assert_eq!(captured.len(), 1);
    captured.pop().expect("role request")
}

#[tokio::test]
async fn named_roles_match_delegation_in_terminal_and_print() {
    let mut fixture = fixture("roles", &[("statusline.gleam", STATUS)]).await;
    fixture.cwd = fixture.root.join("project");
    let global = fixture.root.join(".config/pank");
    for (dir, text) in [(&global, "private global"), (&fixture.cwd, "project rules")] {
        fs::create_dir_all(dir).await.expect("directory");
        let file = dir.join("AGENTS.md");
        fs::write(file, text).await.expect("instructions");
    }
    let plan = fixture.root.join("PLAN.md");
    let project_plan = fixture.cwd.join("PLAN.md");
    fs::rename(plan, project_plan).await.expect("project plan");
    let config = fixture.root.join("config.gleam");
    skill(&fixture.cwd, "guide", "demo", "role guidance").await;
    skill(&fixture.cwd, "personal", "private", "parent skills").await;
    let settings = NAMED
        .replace(
            "c.subagent(name, prompt, model, tools)",
            r#"c.Subagent(..c.subagent(name, prompt, model, tools), no_skills: True, skills: ["guide"], inject_skills: True)"#,
        )
        .replace("subagents:", r#"skills: ["personal"], subagents:"#);
    for (name, effort, prompt) in [
        ("worker", "high", "build only"),
        ("reviewer", "low", "review only"),
    ] {
        let collision = fixture.cwd.join(prompt);
        fs::write(collision, "untrusted workspace text")
            .await
            .expect("collision");
        fs::write(&config, &settings)
            .await
            .expect("delegating config");
        let parent = headless(&fixture, "delegate");
        let delegated = role_request(&fixture, name, parent).await;
        assert_eq!(
            delegated.pointer("/reasoning/effort").expect("effort"),
            effort
        );
        assert_eq!(delegated.get("tier").expect("fast"), "priority");
        let instructions = delegated
            .get("instructions")
            .and_then(serde_json::Value::as_str)
            .expect("prompt");
        assert_eq!(instructions.matches(prompt).count(), 1);
        assert!(instructions.contains("project rules"));
        assert!(instructions.contains("role guidance"));
        assert!(!instructions.contains("personal/SKILL.md"));
        assert!(!instructions.contains("private global") && !instructions.contains("parent only"));
        let tools = tool_names(&delegated);
        assert!(tools.contains("background_start"));
        assert_eq!(tools.contains("edit"), name == "worker");
        assert!(!tools.contains("sessions_read"));
        assert!(!tools.contains("subagents_spawn"));
        let assignment = "## Phase 5: Review\n\nKeep this original scope even if PLAN.md is renumbered. Do not select work by the old number.";
        let expected = serde_json::json!([{"role":"user","content":assignment}]);
        assert_eq!(delegated.get("input"), Some(&expected));
        let mut direct = delegated;
        let input = direct.get_mut("input").expect("role input");
        *input = serde_json::json!([{"role":"user","content":"Phase 5"}]);
        let flags = ["--role", name, "--phase", "5", "--print"];
        let task = cli(&fixture, &flags);
        let isolated = role_request(&fixture, name, task).await;
        assert_eq!(direct, isolated);
        let unchanged = fs::read_to_string(&config).await.expect("settings");
        assert_eq!(unchanged, settings);
        let selected = select_role(&settings, name);
        fs::write(&config, selected).await.expect("selected role");
        let print = headless(&fixture, "Phase 5");
        let printed = role_request(&fixture, name, print).await;
        assert_eq!(direct, printed);
        let session = terminal(&fixture);
        let interactive = role_request(&fixture, name, session).await;
        assert_eq!(direct, interactive);
    }
    fs::remove_dir_all(&fixture.root).await.expect("cleanup");
}

async fn skill(root: &path::Path, location: &str, name: &str, body: &str) {
    let directory = root.join(location);
    fs::create_dir_all(&directory)
        .await
        .expect("skill directory");
    let file = directory.join("SKILL.md");
    let source = format!("---\nname: {name}\ndescription: When using {name}\n---\n{body}");
    fs::write(file, source).await.expect("skill");
}

async fn preview(fixture: &Fixture, flags: &[&str]) -> String {
    let mut args = vec![
        "--no-config",
        "--no-extensions",
        "--no-tools",
        "--load-agents-md",
        "false",
    ];
    args.extend_from_slice(flags);
    let output = tokio::select! {
        result = cli(fixture, &args) => result,
        _ = fixture.server.accept() => panic!("preview contacted provider"),
    };
    success(&output);
    String::from_utf8(output.stdout).expect("preview")
}

#[tokio::test]
async fn skill_variants_in_isolated_previews() {
    let mut fixture = fixture("skills", &[]).await;
    fixture.cwd = fixture.root.join("project");
    skill(&fixture.root, "skills/global", "global", "global body").await;
    skill(&fixture.cwd, ".pank/skills/demo", "demo", "automatic").await;
    skill(&fixture.cwd, "a", "demo", "old [notes](notes.md)").await;
    skill(&fixture.cwd, "b", "demo", "new version").await;
    skill(&fixture.cwd, "extra", "extra", "other").await;
    let automatic = preview(&fixture, &["--show-prompt"]).await;
    assert!(automatic.contains("When using global") && automatic.contains("When using demo"));
    assert!(!automatic.contains("global body"));
    let baseline = preview(&fixture, &["--show-prompt", "--no-skills"]).await;
    assert!(!baseline.contains("SKILL.md"));
    let one = preview(&fixture, &["--show-prompt", "--no-skills", "--skills", "a"]).await;
    assert_eq!(one.matches("SKILL.md").count(), 1);
    assert!(one.contains("When using demo") && !one.contains("notes.md"));
    let injected = preview(
        &fixture,
        &[
            "--show-prompt",
            "--no-skills",
            "--skills",
            "a/SKILL.md",
            "--inject-skills",
        ],
    )
    .await;
    let expected = one.replace(
        "Read the skill when relevant.",
        "---\nname: demo\ndescription: When using demo\n---\nold [notes](notes.md)",
    );
    assert_eq!(injected, expected);
    let directory = fixture.cwd.join("a");
    assert!(injected.contains(&format!(
        "relative references from: {}\n",
        directory.display()
    )));
    let combined = preview(
        &fixture,
        &[
            "--show-prompt",
            "--skills",
            "b",
            "--skills",
            "extra/SKILL.md",
            "--exclude-skills",
            "global",
            "--inject-skills",
        ],
    )
    .await;
    assert!(combined.contains("new version") && combined.contains("other"));
    assert!(!combined.contains("automatic") && !combined.contains("global"));
    let report = preview(
        &fixture,
        &[
            "--show-config",
            "--no-skills",
            "--skills",
            "a",
            "--inject-skills",
        ],
    )
    .await;
    assert!(!report.contains("notes.md"));
    let settings: serde_json::Value = serde_json::from_str(&report).expect("settings");
    assert_eq!(
        settings.pointer("/skills/0/scope").expect("scope"),
        "explicit"
    );
    assert_eq!(settings.get("inject-skills").expect("mode"), true);
    assert_eq!(settings.pointer("/sources/skills").expect("source"), "cli");
    fs::remove_dir_all(&fixture.root).await.expect("cleanup");
}

#[tokio::test]
async fn skill_block_descriptions() {
    let fixture = fixture("blocks", &[]).await;
    let path = fixture.cwd.join("SKILL.md");
    for (marker, separator) in [(">-", " "), (">", " "), ("|", "\n"), ("|-", "\n")] {
        let source = format!(
            "---\nname: folding\ndescription: {marker}\n  First line\n  second line\nmetadata: hidden\n---\nHidden body"
        );
        fs::write(&path, source).await.expect("skill");
        let text = preview(
            &fixture,
            &["--show-prompt", "--no-skills", "--skills", "SKILL.md"],
        )
        .await;
        let expected = format!("Skill: folding — First line{separator}second line\nPath:");
        assert!(text.contains(&expected), "{text}");
        assert!(!text.contains("hidden") && !text.contains("Hidden body"));
    }
    fs::remove_dir_all(&fixture.root).await.expect("cleanup");
}

#[tokio::test]
async fn invalid_skills_fail_before_request() {
    let fixture = fixture("invalid-skills", &[]).await;
    skill(&fixture.cwd, "a", "demo", "one").await;
    skill(&fixture.cwd, "b", "demo", "two").await;
    for (path, reason) in [("missing", "missing"), ("b", "Ambiguous explicit skill")] {
        let flags = [
            "--no-skills",
            "--skills",
            "a",
            "--skills",
            path,
            "-p",
            "test",
        ];
        let output = tokio::select! {
            result = cli(&fixture, &flags) => result,
            _ = fixture.server.accept() => panic!("invalid skills contacted provider"),
        };
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && error.contains(reason),
            "{error}"
        );
    }
    fs::remove_dir_all(&fixture.root).await.expect("cleanup");
}

#[tokio::test]
async fn gleam_prompt_is_literal_even_when_a_file_matches() {
    let fixture = fixture(
        "prompt-collision",
        &[("selected.gleam", NAMED), ("parent only", "file contents")],
    )
    .await;
    for (flags, expected) in [
        (
            vec!["--config", "selected.gleam", "--show-prompt"],
            "parent only",
        ),
        (
            vec![
                "--config",
                "selected.gleam",
                "--system-prompt",
                "parent only",
                "--show-prompt",
            ],
            "file contents",
        ),
    ] {
        let output = cli(&fixture, &flags).await;
        success(&output);
        let text = String::from_utf8_lossy(&output.stdout);
        assert_eq!(text.trim(), format!("{GUIDANCE}\n\n{expected}"));
    }
    fs::remove_dir_all(&fixture.root).await.expect("cleanup");
}

#[tokio::test]
async fn only_selected_preset_receives_cli_preferences() {
    let fixture = fixture("mixed", &[]).await;
    let config = fixture.root.join("config.gleam");
    let astra = "codex/gpt-6.3-astra:medium";
    let claude = "claude/claude-opus-5-6:medium";
    let presets = |first: &str, second: &str| {
        format!(
            r#"import pank/config as c
pub fn settings() {{ c.Settings(..c.defaults(), models: [c.preset("{first}"), c.preset("{second}")]) }}"#
        )
    };
    for second in [claude, "openai/gpt-5.4:low"] {
        let source = presets(astra, second);
        fs::write(&config, source).await.expect("mixed presets");
        for (flags, effort, fast) in [
            (
                vec!["--no-extensions", "--fast", "--show-config"],
                "medium",
                true,
            ),
            (
                vec!["--no-extensions", "--effort", "ultra", "--show-config"],
                "ultra",
                false,
            ),
        ] {
            let output = cli(&fixture, &flags).await;
            success(&output);
            let settings: serde_json::Value =
                serde_json::from_slice(&output.stdout).expect("preview");
            assert_eq!(settings.get("model").expect("model"), "codex/gpt-6.3-astra");
            assert_eq!(settings.get("effort").expect("effort"), effort);
            assert_eq!(settings.get("fast").expect("fast"), fast);
        }
    }
    let source = presets(claude, astra);
    fs::write(&config, source).await.expect("Claude selected");
    for (flags, reason) in [
        (vec!["--fast", "--show-config"], "Fast unavailable"),
        (
            vec!["--effort", "ultra", "--show-config"],
            "invalid reasoning effort",
        ),
    ] {
        let output = cli(&fixture, &flags).await;
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && error.contains(reason),
            "{error}"
        );
    }
    fs::remove_dir_all(&fixture.root).await.expect("cleanup");
}

#[tokio::test]
async fn retired_extensions_do_not_add_flags_or_run() {
    let source = r#"(extension-flag "report-rows" "integer" 3 "Set the row count")"#;
    let fixture = fixture("retired", &[("flags.scm", source)]).await;
    let help = cli(&fixture, &["--help"]).await;
    success(&help);
    assert!(!String::from_utf8_lossy(&help.stdout).contains("report-rows"));
    for args in [
        ["--report-rows", "7", "--show-config"],
        ["-e", "flags.scm", "--show-config"],
    ] {
        let rejected = cli(&fixture, &args).await;
        assert!(!rejected.status.success());
    }
    fs::remove_dir_all(&fixture.root).await.expect("cleanup");
}
#[tokio::test]
async fn isolated_previews() {
    let mut fixture = fixture("preview", &[("selected.gleam", NAMED)]).await;
    fixture.cwd = fixture.root.join("project");
    let global = fixture.root.join(".config/pank");
    for (dir, body) in [(&global, "global"), (&fixture.cwd, "project only")] {
        fs::create_dir_all(dir).await.expect("directory");
        let file = dir.join("AGENTS.md");
        fs::write(file, body).await.expect("rules");
    }
    let config = fixture.root.join("config.gleam");
    fs::write(
        config,
        r#"pub fn settings() { panic as "unexpected personal config" }"#,
    )
    .await
    .expect("personal config");
    let path = fixture.cwd.join("extra.md");
    fs::write(path, "additional").await.expect("prompt file");
    let baseline = cli(
        &fixture,
        &[
            "--no-config",
            "--no-extensions",
            "--show-prompt",
            "--no-system-prompt",
            "--load-agents-md",
            "false",
        ],
    )
    .await;
    success(&baseline);
    let base_text = String::from_utf8_lossy(&baseline.stdout);
    assert_eq!(base_text.trim(), GUIDANCE);
    let worker = cli(
        &fixture,
        &[
            "--config",
            "../selected.gleam",
            "--no-extensions",
            "--role",
            "worker",
            "--show-prompt",
            "--append-system-prompt",
            "extra.md",
            "--append-system-prompt",
            "last",
        ],
    )
    .await;
    success(&worker);
    let text = String::from_utf8_lossy(&worker.stdout);
    assert_eq!(text.matches("build only").count(), 1);
    assert!(!text.contains("global") && !text.contains("parent only"));
    assert!(
        text.trim().ends_with("project only\n\nadditional\n\nlast"),
        "{text}"
    );
    let explicit = cli(
        &fixture,
        &[
            "--no-config",
            "--load-agents-md",
            "extra.md",
            "--system-prompt",
            "replacement",
            "--show-prompt",
        ],
    )
    .await;
    success(&explicit);
    let explicit_text = String::from_utf8_lossy(&explicit.stdout);
    assert!(explicit_text.contains("replacement") && explicit_text.contains("additional"));
    assert!(!explicit_text.contains("global") && !explicit_text.contains("project only"));
    let sessions = fixture.root.join("sessions");
    assert!(!sessions.exists());
    fs::remove_dir_all(&fixture.root).await.expect("cleanup");
}

#[tokio::test]
async fn preview_without_services() {
    let fixture = fixture("services", &[]).await;
    let config = fixture.root.join("config.gleam");
    let source = r#"import pank/config as c
pub fn settings() { c.Settings(..c.defaults(), system_prompt: "private fixture", mcp_servers: [c.McpServer("fixture", c.Process(["sh", "-c", "touch started"], []))]) }"#;
    fs::write(&config, source).await.expect("config");
    let flags = [
        "--show-config",
        "--model",
        "codex/gpt-6.3-astra",
        "--effort",
        "high",
        "--fast",
        "true",
        "--tools",
        "background",
        "--exclude-tools",
        "background_stop",
    ];
    let output = tokio::select! {
        result = cli(&fixture, &flags) => result,
        _ = fixture.server.accept() => panic!("preview contacted provider"),
    };
    success(&output);
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(!text.contains("private fixture") && !text.contains("touch started"));
    let settings: serde_json::Value = serde_json::from_slice(&output.stdout).expect("preview");
    assert_eq!(
        settings.pointer("/sources/system-prompt").expect("source"),
        "config"
    );
    assert_eq!(settings.pointer("/sources/model").expect("model"), "cli");
    assert_eq!(settings.get("fast").expect("fast"), true);
    assert_eq!(settings.get("effort").expect("effort"), "high");
    let names = settings
        .get("tools")
        .and_then(serde_json::Value::as_array)
        .expect("names");
    let offered: std::collections::BTreeSet<_> =
        names.iter().filter_map(serde_json::Value::as_str).collect();
    let expected = std::collections::BTreeSet::from([
        "background_start",
        "background_list",
        "background_status",
        "background_wait",
        "background_input",
    ]);
    assert_eq!(offered, expected);
    assert!(!text.contains("background_stop"));
    let sessions = fixture.root.join("sessions");
    assert!(!sessions.exists());
    let server = async {
        loop {
            let (socket, _) = capture(&fixture.server).await;
            let done = reply("finished");
            respond(socket, &[done], 100).await;
        }
    };
    let task = cli(&fixture, &["--no-mcp", "--no-tools", "-p", "hello"]);
    let result = bounded(server, task).await;
    success(&result);
    let marker = fixture.root.join("started");
    assert!(!marker.exists());
    fs::remove_dir_all(&fixture.root).await.expect("cleanup");
}

#[tokio::test]
async fn session_allowlist_grants_only_read() {
    let fixture = fixture("session-read", &[]).await;
    let flags = ["--no-mcp", "--show-config", "--tools", "sessions_read"];
    let output = cli(&fixture, &flags).await;
    success(&output);
    let settings: serde_json::Value = serde_json::from_slice(&output.stdout).expect("preview");
    let tools = settings.get("tools").expect("tools");
    assert_eq!(tools, &serde_json::json!(["sessions_read"]));
    fs::remove_dir_all(&fixture.root).await.expect("cleanup");
}

#[tokio::test]
async fn excluded_tool_is_not_callable() {
    let fixture = fixture("exclude", &[]).await;
    let flags = [
        "--no-config",
        "--no-mcp",
        "--tools",
        "read,write",
        "--exclude-tools",
        "write",
        "-p",
        "attempt write",
    ];
    let server = async {
        let (socket, body) = capture(&fixture.server).await;
        let offered = body
            .get("tools")
            .and_then(serde_json::Value::as_array)
            .expect("tools");
        assert_eq!(offered.len(), 1);
        assert_eq!(body.pointer("/tools/0/name").expect("tool"), "read");
        let args = serde_json::json!({"path":"forbidden", "content":"not allowed"});
        let write = call("write", "attempt", &args);
        respond(socket, &[write], 100).await;
        let (retry, request) = capture(&fixture.server).await;
        let message = last(&request);
        assert!(message.contains("unknown tool write"), "{message}");
        let done = reply("finished");
        respond(retry, &[done], 100).await;
        std::future::pending::<()>().await;
    };
    let task = cli(&fixture, &flags);
    let output = bounded(server, task).await;
    success(&output);
    let forbidden = fixture.cwd.join("forbidden");
    assert!(!forbidden.exists());
    fs::remove_dir_all(&fixture.root).await.expect("cleanup");
}

#[tokio::test]
async fn invalid_cli_stops_before_provider_contact() {
    let fixture = fixture("invalid-cli", &[]).await;
    for args in [
        vec!["--phase", "0", "--print"],
        vec!["--phase", "5", "--print", "other"],
        vec!["--no-config", "--config", "config.gleam", "-p", "test"],
        vec![
            "--model",
            "codex/gpt-6.3-astra:low",
            "--effort",
            "high",
            "-p",
            "test",
        ],
        vec!["--effort", "invalid", "-p", "test"],
        vec!["--tools", "read", "--no-tools", "-p", "test"],
        vec!["--tools", "unknown", "-p", "test"],
    ] {
        let output = tokio::select! {
            result = cli(&fixture, &args) => result,
            _ = fixture.server.accept() => panic!("contacted provider for {args:?}"),
        };
        assert!(!output.status.success(), "{args:?}");
    }
    fs::remove_dir_all(&fixture.root).await.expect("cleanup");
}

#[tokio::test]
async fn bad_role_stops_before_provider_contact() {
    let fixture = fixture("bad-role", &[("statusline.gleam", STATUS)]).await;
    let config = fixture.root.join("config.gleam");
    for (name, settings, reason) in [
        ("missing", NAMED.to_owned(), "Unknown subagent role"),
        (
            "worker",
            NAMED.replace("high", "invalid"),
            "invalid reasoning effort",
        ),
        (
            "reviewer",
            NAMED.replace("background", "missing_tool"),
            "missing_tool",
        ),
    ] {
        let selected = select_role(&settings, name);
        fs::write(&config, selected).await.expect("settings");
        let output = tokio::select! {
            result = headless(&fixture, "Phase 5") => result,
            _ = fixture.server.accept() => panic!("contacted provider"),
        };
        assert!(!output.status.success());
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains(reason), "{error}");
        if reason == "missing_tool" {
            let task = terminal(&fixture);
            let limit = Duration::from_secs(30);
            tokio::select! {
                result = tokio::time::timeout(limit, task) => {
                    let interactive = result.expect("terminal deadline");
                    success(&interactive);
                }
                _ = fixture.server.accept() => panic!("terminal contacted provider"),
            }
        }
    }
    fs::remove_dir_all(&fixture.root).await.expect("cleanup");
}

async fn workspace_child(server: &net::TcpListener) {
    let (parent, _) = capture(server).await;
    let args = serde_json::json!({"role":"builder", "phase":7_u8,"cwd":"worker"});
    let spawn = call("subagents_spawn", "workspace", &args);
    respond(parent, &[spawn], 100).await;
    let (one, first) = capture(server).await;
    let (two, second) = capture(server).await;
    let (worker, request, waiting, body) = if last(&first).contains("Phase 7") {
        (one, first, two, second)
    } else {
        (two, second, one, first)
    };
    let assignment = "## Phase 7: workspace plan\n\nKeep this original scope even if PLAN.md is renumbered. Do not select work by the old number.";
    assert_eq!(
        request.get("input"),
        Some(&serde_json::json!([{"role":"user","content":assignment}]))
    );
    let prompt = request
        .get("instructions")
        .expect("instructions")
        .to_string();
    assert!(prompt.contains("workspace rules"), "{prompt}");
    let id = delegation::session(&body, "workspace");
    respond(waiting, &[reply("waiting")], 100).await;
    let read = call("read", "plan", &serde_json::json!({"path":"PLAN.md"}));
    respond(worker, &[read], 100).await;
    let (child, data) = capture(server).await;
    assert!(last(&data).contains("workspace plan"));
    respond(child, &[reply("read assignment")], 100).await;
    let (review, notice) = capture(server).await;
    let expected = format!("Subagent {id} (builder): read assignment");
    assert!(last(&notice).contains(&expected));
    let close = call(
        "subagents_terminate",
        "terminate",
        &serde_json::json!({"id":id}),
    );
    respond(review, &[close], 100).await;
    let (reader, result) = capture(server).await;
    let terminated = format!("Subagent {id} terminated.");
    assert!(last(&result).contains(&terminated));
    let lookup = call(
        "sessions_read",
        "lookup",
        &serde_json::json!({"id":id,"tools":true}),
    );
    respond(reader, &[lookup], 100).await;
    let (done, transcript) = capture(server).await;
    let page = last(&transcript);
    for item in [id, "Phase 7", "workspace plan", "read assignment"] {
        assert!(page.contains(item), "{page}");
    }
    respond(done, &[reply("finished")], 100).await;
    std::future::pending::<()>().await;
}

#[tokio::test]
async fn terminated_worker_keeps_its_workspace_transcript() {
    let fixture = fixture("workspace", &[("listeners/shout.gleam", SHOUT)]).await;
    let config = CONFIG.replace(
        "..builder, load_agents_md: c.NoAgentsMd",
        "..builder, load_agents_md: c.ProjectAgentsMd",
    );
    let settings = fixture.root.join("config.gleam");
    fs::write(settings, config).await.expect("config");
    let workspace = fixture.root.join("worker");
    fs::create_dir(&workspace).await.expect("workspace");
    let agents = workspace.join("AGENTS.md");
    fs::write(agents, "workspace rules")
        .await
        .expect("instructions");
    let plan = workspace.join("PLAN.md");
    fs::write(plan, "## Phase 7: workspace plan")
        .await
        .expect("plan");
    let provider = workspace_child(&fixture.server);
    let task = headless(&fixture, "delegate");
    let output = bounded(provider, task).await;
    assert!(output.status.success(), "{output:?}");
    fs::remove_dir_all(&fixture.root).await.expect("cleanup");
}

#[tokio::test]
async fn worker_hands_off_within_its_context_window() {
    let fixture = fixture("window", &[("listeners/shout.gleam", SHOUT)]).await;

    let settings = CONFIG.replace("builder", "worker").replace(
        "..c.defaults(),",
        r#"..c.defaults(), context_overrides: [c.ModelLimit("codex", "gpt-6.3-astra", 200_000)],"#,
    );
    let config = fixture.root.join("config.gleam");
    fs::write(config, settings).await.expect("worker role");
    let file = fixture.root.join("large.txt");
    let large = "x".repeat(60_000);
    fs::write(&file, large).await.expect("file");
    let provider = async {
        loop {
            let (socket, request) = capture(&fixture.server).await;
            let message = last(&request);
            assert!(
                !request.to_string().contains("xxxx"),
                "worker exceeded its window"
            );
            if message.contains("Current runtime state supersedes earlier reports") {
                let input = request.get("input").expect("input").to_string();
                assert_eq!(input.matches("Phase 1").count(), 1, "{input}");
                respond(socket, &[reply("handed off")], 100).await;
            } else if message.contains("delegate") {
                let arguments = serde_json::json!({"role":"worker","phase":1_u8});
                respond(socket, &[call("subagents_spawn", "spawn", &arguments)], 100).await;
            } else if message.contains("Phase 1") {
                let arguments = serde_json::json!({"path":file});
                let first = call("read", "first", &arguments);
                let second = call("read", "second", &arguments);
                respond(socket, &[first, second], 190_000).await;
            } else if message.contains("(worker):") {
                assert!(message.contains("handed off"), "{message}");
                respond(socket, &[reply("finished")], 100).await;
            } else {
                respond(socket, &[reply("waiting")], 100).await;
            }
        }
    };
    let process = headless(&fixture, "delegate");
    let output = bounded(provider, process).await;
    success(&output);
    fs::remove_dir_all(&fixture.root).await.expect("cleanup");
}
