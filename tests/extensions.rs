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

const FLAG_AGENT: &str = r#"
(define expanded (extension-flag "report-expanded" "boolean" #f "Expand the report"))
(define rows (extension-flag "report-rows" "integer" 3 "Set the row count"))
(define label (extension-flag "report-label" "string" "fixture-label" "Set the label"))
(register-tool "report_flags" "Report flags" "{\"type\":\"object\"}" (lambda (_args)
  (string-append (if expanded "expanded" "compact") ":"
                 (number->string (+ rows 1)) ":" label)))"#;

const GUIDANCE: &str = "Never display credentials.\nCompacting context or changing turn selection invalidates the cached prefix from the first change. Prefer appending normally; use compact_context when available and tool history consumes the budget.";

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

const SHOUT: &str = r#"(register-tool "shout" "Repeat text loudly"
  "{\"type\":\"object\",\"properties\":{\"text\":{\"type\":\"string\"}},\"required\":[\"text\"]}"
  (lambda (arguments) (string-append (string->upper (ui-field arguments "text")) "!")))"#;

const STATUS: &str = r#"import pank/status as s
pub fn render(data: s.Status) -> s.Rows { [[s.Remaining(data.phase, "")]] }"#;

const SESSION: [&str; 9] = [
    "session_start",
    "model_change",
    "turn_start",
    "message user",
    "tool_start",
    "tool_end",
    "message assistant",
    "turn_end done",
    "session_end",
];

struct Fixture {
    cwd: path::PathBuf,
    root: path::PathBuf,
    server: net::TcpListener,
}

fn select_role(settings: &str, name: &str) -> String {
    let field = format!(r#"role: c.Present("{name}"), subagents:"#);
    settings.replace("subagents:", &field)
}

fn trace(file: &path::Path) -> String {
    format!(
        r#"(define out (open-output-file "{}"))
(define (record event)
  (define detail (or (ui-field event "role") (ui-field event "outcome")))
  (display (string-append (ui-field event "agent") " " (ui-field event "name")
                          (if detail (string-append " " detail) "") "\n") out)
  (flush-output-port out)
  #f)
(for-each (lambda (name) (on name record))
  '("session_start" "session_end" "turn_start" "turn_end" "message"
    "tool_start" "tool_end" "model_change" "job_start" "job_end"))"#,
        file.display()
    )
}

fn sequence(log: &str, agent: &str) -> Vec<String> {
    let prefix = format!("{agent} ");
    log.lines()
        .filter_map(|line| line.strip_prefix(&prefix))
        .map(str::to_owned)
        .collect()
}

fn expected() -> Vec<String> {
    SESSION.into_iter().map(str::to_owned).collect()
}

async fn fixture(name: &str, extensions: &[(&str, &str)]) -> Fixture {
    let server = net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let id = std::process::id();
    let root = env::temp_dir().join(format!("pank-extensions-{name}-{id}"));
    fs::create_dir_all(&root).await.expect("directory");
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

#[tokio::test]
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
async fn sessions_emit_matching_events_and_run_registered_tools() {
    let log = env::temp_dir().join(format!("pank-trace-{}", std::process::id()));
    let source = trace(&log);
    let sources = [
        ("trace.scm", source.as_str()),
        ("shout.scm", SHOUT),
        ("statusline.gleam", STATUS),
    ];
    let fixture = fixture("trace", &sources).await;
    let server = serve(&fixture.server);
    let run = async {
        let output = headless(&fixture, "hello").await;
        success(&output);
        let main = fs::read_to_string(&log).await.expect("headless trace");
        assert_eq!(sequence(&main, "main"), expected(), "{main}");
        let delegated = headless(&fixture, "delegate").await;
        success(&delegated);
        let worker = fs::read_to_string(&log).await.expect("worker trace");
        assert_eq!(sequence(&worker, "builder"), expected(), "{worker}");
        let interaction = terminal(&fixture).await;
        success(&interaction);
        let interactive = fs::read_to_string(&log).await.expect("terminal trace");
        assert_eq!(sequence(&interactive, "main"), expected(), "{interactive}");
    };
    bounded(server, run).await;
    fs::remove_dir_all(&fixture.root).await.expect("cleanup");
    fs::remove_file(log).await.expect("cleanup trace");
}

#[tokio::test]
async fn handlers_run_independently_and_steer_the_session() {
    let fixture = fixture(
        "steer",
        &[
            ("a-broken.scm", r#"(on "message" (lambda (event) (error "broken handler")))"#),
            (
                "b-steer.scm",
                r#"(on "message" (lambda (event)
                  (if (equal? (ui-field event "text") "hello") (action-steer "change course") #f)))"#,
            ),
            (
                "c-notice.scm",
                r#"(on "message" (lambda (event) (action-notice (string-append "heard " (ui-field event "text")))))"#,
            ),
        ],
    )
    .await;
    let provider = async {
        let (first, _) = capture(&fixture.server).await;
        respond(first, &[reply("first")], 100).await;
        let (second, request) = capture(&fixture.server).await;
        assert!(last(&request).contains("change course"));
        respond(second, &[reply("second")], 100).await;
        std::future::pending::<()>().await;
    };
    let process = headless(&fixture, "hello");
    let output = bounded(provider, process).await;
    success(&output);
    let notices = String::from_utf8_lossy(&output.stderr);
    for text in [
        "a-broken.scm: message:",
        "broken handler",
        "heard hello",
        "heard change course",
        "heard second",
    ] {
        assert!(notices.contains(text), "{text}: {notices}");
    }
    fs::remove_dir_all(&fixture.root).await.expect("cleanup");
}

#[tokio::test]
async fn compaction_reports_the_trigger_before_continuation() {
    let source = r#"(on "session_compact" (lambda (event)
        (action-notice (string-append "compacted: " (ui-field event "trigger")))))"#;
    let fixture = fixture("compaction", &[("observe.scm", source)]).await;
    let provider = async {
        let (first, _) = capture(&fixture.server).await;
        let args = serde_json::json!({"note":"preserve this fact"});
        let request = call("compact_context", "compact", &args);
        respond(first, &[request], 100).await;
        let (second, body) = capture(&fixture.server).await;
        assert!(body.to_string().contains("preserve this fact"));
        respond(second, &[reply("continued")], 100).await;
        std::future::pending::<()>().await;
    };
    let process = headless(&fixture, "hello");
    let output = bounded(provider, process).await;
    success(&output);
    let notices = String::from_utf8_lossy(&output.stderr);
    assert_eq!(notices.matches("compacted: agent").count(), 1, "{notices}");
    fs::remove_dir_all(&fixture.root).await.expect("cleanup");
}

#[tokio::test]
async fn cancelled_compaction_has_no_error() {
    use pank::events;
    let (commands, mut receiver) = tokio::sync::mpsc::unbounded_channel();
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
            | events::Command::Receive { .. }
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
    assert!(receiver.is_empty());
}

#[tokio::test]
async fn handlers_cancel_the_running_turn() {
    let source = r#"(on "tool_start" (lambda (event) (action-cancel)))
      (on "turn_end" (lambda (event) (action-notice (string-append "ended " (ui-field event "outcome")))))"#;
    let fixture = fixture("cancel", &[("cancel.scm", source)]).await;
    let provider = async {
        let (first, _) = capture(&fixture.server).await;
        let arguments = serde_json::json!({"command":"sleep 20"});
        respond(first, &[call("bash", "sleep", &arguments)], 100).await;
        std::future::pending::<()>().await;
    };
    let process = headless(&fixture, "hello");
    let output = bounded(provider, process).await;
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{errors}");
    assert!(errors.contains("Cancelled by an extension"), "{errors}");
    assert!(errors.contains("ended cancelled"), "{errors}");
    fs::remove_dir_all(&fixture.root).await.expect("cleanup");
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
                respond(socket, &[read], 204_000).await;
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
        let flags = ["--role", name, "--phase", "5", "--print"];
        let task = cli(&fixture, &flags);
        let isolated = role_request(&fixture, name, task).await;
        assert_eq!(delegated, isolated);
        let unchanged = fs::read_to_string(&config).await.expect("settings");
        assert_eq!(unchanged, settings);
        let selected = select_role(&settings, name);
        fs::write(&config, selected).await.expect("selected role");
        let print = headless(&fixture, "Phase 5");
        let printed = role_request(&fixture, name, print).await;
        assert_eq!(delegated, printed);
        let session = terminal(&fixture);
        let interactive = role_request(&fixture, name, session).await;
        assert_eq!(delegated, interactive);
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

async fn flag_report(fixture: &Fixture, args: &[&str], expected: &str) {
    let mut flags = args.to_vec();
    flags.extend(["-p", "flags"]);
    let server = async {
        let (socket, _) = capture(&fixture.server).await;
        let data = serde_json::json!({});
        let request = call("report_flags", "flags", &data);
        respond(socket, &[request], 100).await;
        let (next, body) = capture(&fixture.server).await;
        let message = last(&body);
        assert!(message.contains(expected), "{message}");
        let done = reply("finished");
        respond(next, &[done], 100).await;
        std::future::pending::<()>().await;
    };
    let task = cli(fixture, &flags);
    let output = bounded(server, task).await;
    success(&output);
}
#[tokio::test]
async fn extension_flags_reach_scheme_and_redact_text() {
    let fixture = fixture("flags", &[("flags.scm", FLAG_AGENT)]).await;
    let help = cli(&fixture, &["--help"]).await;
    success(&help);
    let text = String::from_utf8_lossy(&help.stdout);
    for item in [
        "--report-expanded",
        "Expand the report",
        "--report-rows",
        "--report-label",
    ] {
        assert!(text.contains(item), "{text}");
    }
    assert!(!text.contains("fixture-label"));
    flag_report(&fixture, &[], "compact:4:fixture-label").await;
    let flags = [
        "--report-expanded",
        "--report-rows=7",
        "--report-label",
        "local-label",
    ];
    flag_report(&fixture, &flags, "expanded:8:local-label").await;
    let mut config_args = flags.to_vec();
    config_args.push("--show-config");
    let preview = cli(&fixture, &config_args).await;
    success(&preview);
    let report = String::from_utf8_lossy(&preview.stdout);
    assert!(!report.contains("local-label") && !report.contains("fixture-label"));
    let settings: serde_json::Value = serde_json::from_slice(&preview.stdout).expect("preview");
    let expected = serde_json::json!({
        "report-expanded": {"source":"cli", "value":true},
        "report-rows": {"source":"cli", "value":7_isize},
        "report-label": {"source":"cli", "value":"[redacted]"}
    });
    assert_eq!(settings.get("extensions").expect("flags"), &expected);
    fs::remove_dir_all(&fixture.root).await.expect("cleanup");
}

#[tokio::test]
async fn extension_flags_ignore_quoted_data() {
    let source = r#"(define example '(extension-flag "quoted" "integer" 5 "Quoted"))
        (define nested (quote ((extension-flag "nested" "boolean" #f "Nested"))))
        (define template `((extension-flag "template" "integer" 4 "Template")))
        (define syntax-example #'(extension-flag "syntax-data" "integer" 1 "Syntax data"))
        (define actual (extension-flag "actual" "boolean" #f "Real option"))"#;
    let fixture = fixture("flag-data", &[("flags.scm", source)]).await;
    let output = cli(&fixture, &["--help"]).await;
    success(&output);
    let help = String::from_utf8_lossy(&output.stdout);
    assert!(help.contains("--actual"));
    for name in ["--quoted", "--nested", "--template", "--syntax-data"] {
        assert!(!help.contains(name), "unexpected {name}");
    }
    fs::remove_dir_all(&fixture.root).await.expect("cleanup");
}

#[tokio::test]
async fn extension_flags_follow_discovery_and_explicit_selection() {
    let fixture = fixture("flag-discovery", &[("flags.scm", FLAG_AGENT)]).await;
    let help = cli(&fixture, &["--no-extensions", "--help"]).await;
    success(&help);
    let text = String::from_utf8_lossy(&help.stdout);
    assert!(!text.contains("--report-expanded"));
    let rejected = cli(
        &fixture,
        &["--no-extensions", "--report-expanded", "--show-config"],
    )
    .await;
    let error = String::from_utf8_lossy(&rejected.stderr);
    assert!(
        !rejected.status.success() && error.contains("--report-expanded"),
        "{error}"
    );
    let disabled = cli(&fixture, &["--no-extensions", "--show-config"]).await;
    success(&disabled);
    let report = String::from_utf8_lossy(&disabled.stdout);
    assert!(!report.contains("report-expanded"));
    let flags = ["--no-extensions", "--report-expanded", "-e", "flags.scm"];
    flag_report(&fixture, &flags, "expanded:4:fixture-label").await;
    fs::remove_dir_all(&fixture.root).await.expect("cleanup");
}

#[tokio::test]
async fn extension_flags_fail_before_provider_contact() {
    let fixture = fixture("invalid-flags", &[("flags.scm", FLAG_AGENT)]).await;
    let file = fixture.root.join("extra.scm");
    for (name, kind, expected) in [
        ("model", "integer", "Duplicate flag --model"),
        ("report-rows", "integer", "Duplicate flag --report-rows"),
        ("Bad_name", "integer", "Invalid extension-flag"),
        ("wrong-default", "boolean", "Invalid extension-flag"),
        ("wrong-type", "unknown", "Invalid extension-flag"),
    ] {
        let source = format!(r#"(extension-flag "{name}" "{kind}" 1 "Fixture")"#);
        fs::write(&file, source).await.expect("declaration");
        let output = tokio::select! {
            result = headless(&fixture, "local only") => result,
            _ = fixture.server.accept() => panic!("invalid declaration reached provider"),
        };
        let reason = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && reason.contains(expected),
            "{reason}"
        );
    }
    fs::remove_file(&file)
        .await
        .expect("remove invalid declaration");
    for arg in ["--report-expanded=maybe", "--report-rows=invalid"] {
        let output = cli(&fixture, &[arg, "--show-config"]).await;
        let reason = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && reason.contains("invalid value"),
            "{reason}"
        );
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
        "bash_input",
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
    assert_eq!(
        request.get("input"),
        Some(&serde_json::json!([{"role":"user","content":"Phase 7"}]))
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
    let fixture = fixture("workspace", &[("shout.scm", SHOUT)]).await;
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
    fs::write(plan, "workspace plan").await.expect("plan");
    let provider = workspace_child(&fixture.server);
    let task = headless(&fixture, "delegate");
    let output = bounded(provider, task).await;
    assert!(output.status.success(), "{output:?}");
    fs::remove_dir_all(&fixture.root).await.expect("cleanup");
}

#[tokio::test]
async fn worker_hands_off_within_its_context_window() {
    let fixture = fixture("window", &[("shout.scm", SHOUT)]).await;

    let settings = CONFIG.replace("builder", "worker");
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
