#[path = "utils/accounts.rs"]
mod accounts;

#[path = "utils/cache.rs"]
mod cache;

#[path = "utils/delegation.rs"]
mod child;

#[path = "utils/discovery.rs"]
mod discovery;

#[path = "utils/exa.rs"]
mod exa;

#[path = "utils/handoff.rs"]
mod handoff;

#[path = "utils/mcp.rs"]
mod mcp;

#[path = "utils/messenger.rs"]
mod messenger;

#[path = "utils/presets.rs"]
mod presets;

#[path = "utils/progress.rs"]
mod progress;

#[path = "utils/quota.rs"]
mod quota;

#[path = "utils/recovery.rs"]
mod recovery;

#[path = "utils/reference.rs"]
mod reference;

#[path = "utils/resume.rs"]
mod resume;

#[path = "utils/turns.rs"]
mod turns;

#[path = "utils/woodpecker.rs"]
mod woodpecker;

use pank::{chat, context::Conversation, provider, steering};
use tokio::{
    io::{self, AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _},
    net, process,
    sync::mpsc,
};

const WINDOW: std::num::NonZeroU32 = std::num::NonZeroU32::new(272_000).expect("window");

const BUILD: &str = "## Phase 1: Build\n\nKeep this original scope even if PLAN.md is renumbered. Do not select work by the old number.";
const REVIEW: &str = "## Phase 2: Review\n\nKeep this original scope even if PLAN.md is renumbered. Do not select work by the old number.";

async fn request(server: &net::TcpListener, expected: &serde_json::Value) -> net::TcpStream {
    let (socket, data, _) = capture(server).await;
    assert_eq!(data.get("input"), Some(expected));
    if std::env::var_os("PANK_TEST_HOME").is_some() {
        let prompt = data
            .get("instructions")
            .and_then(serde_json::Value::as_str)
            .expect("prompt");
        assert!(prompt.contains("fixture-global-pank"));
        assert!(!prompt.contains("fixture-shadowed"));
        let initial = expected.as_array().is_some_and(|items| items.len() == 1)
            && expected
                .pointer("/0/content")
                .and_then(serde_json::Value::as_str)
                == Some("first");
        let rule = if initial {
            "fixture-reloaded"
        } else {
            "fixture-resumed"
        };
        assert!(prompt.contains(rule));
        if initial {
            assert!(prompt.contains("Reload fixture"));
            assert!(!prompt.contains("Sample body"));
        }
    }
    socket
}

async fn capture(server: &net::TcpListener) -> (net::TcpStream, serde_json::Value, String) {
    let (mut reader, headers) = loop {
        let (socket, _) = server.accept().await.expect("accept");
        let mut reader = io::BufReader::new(socket);
        let mut headers = String::new();
        while !headers.ends_with("\r\n\r\n") {
            let size = reader.read_line(&mut headers).await.expect("read headers");
            assert_ne!(size, 0);
        }
        if !headers.starts_with("GET ") {
            break (reader, headers);
        }
        assert!(headers.starts_with("GET /backend-api/wham/usage "));
        reader
            .get_mut()
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")
            .await
            .expect("status response");
    };
    assert!(headers.starts_with("POST /backend-api/codex/responses "));
    assert!(!headers.to_lowercase().contains("authorization:"));
    let length = headers
        .lines()
        .find_map(|line| line.strip_prefix("content-length: "))
        .expect("length")
        .parse::<usize>()
        .expect("bytes");
    let mut body = vec![0; length];
    reader.read_exact(&mut body).await.expect("body");
    let data: serde_json::Value = serde_json::from_slice(&body).expect("json");
    (reader.into_inner(), data, headers)
}

async fn answer(server: &net::TcpListener, expected: &serde_json::Value, text: &str) {
    let socket = request(server, expected).await;
    respond(socket, text).await;
}

async fn respond(socket: net::TcpStream, text: &str) {
    respond_cached(socket, text, 50_000).await;
}

async fn respond_cached(mut socket: net::TcpStream, text: &str, cached: u32) {
    let completed = serde_json::json!({"type":"response.completed","response":{"usage":{"input_tokens":200_000_u32,"input_tokens_details":{"cached_tokens":cached},"output_tokens":12_345_u32},"output":[{"role":"assistant","content":text}]}});
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_secs();
    let reset = now + 90_000;
    let limits = serde_json::json!({"type":"codex.rate_limits","rate_limits":{"primary":{"window_minutes":10_080_u32,"used_percent":10_u32,"reset_at":reset}}});
    let short = if cached == 0 {
        ""
    } else {
        "x-codex-secondary-window-minutes: 300\r\nx-codex-secondary-used-percent: 25\r\n"
    };
    let data = format!(
        "HTTP/1.1 200 OK\r\n{short}Content-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {limits}\n\ndata: {{\"type\":\"response.output_text.delta\",\"delta\":\"{text}\"}}\n\ndata: {completed}\n\n"
    );
    let bytes = data.as_bytes();
    socket.write_all(bytes).await.expect("write");
}

async fn overridden(server: &net::TcpListener, original: &[serde_json::Value]) {
    let mut next = original.to_vec();
    next.push(serde_json::json!({"role":"assistant","content":"delta"}));
    next.push(serde_json::json!({"role":"user","content":"probe"}));
    let request_body = serde_json::json!(next);
    let mut socket = request(server, &request_body).await;
    wait_for_terminal("steer-release").await;
    let call = serde_json::json!({"type":"function_call","name":"fixture_read","call_id":"probe","arguments":"{\"path\":\"missing-fixture\"}"});
    let completed = serde_json::json!({"type":"response.completed","response":{"output":[call]}});
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {completed}\n\n"
    );
    let bytes = response.as_bytes();
    socket.write_all(bytes).await.expect("tool call");
    next.push(call);
    next.push(
        serde_json::json!({"type":"function_call_output","call_id":"probe","output":"custom read"}),
    );
    next.push(serde_json::json!({"role":"user","content":"steer fixture"}));
    let expected = serde_json::json!(next);
    answer(server, &expected, "overridden").await;
}

#[tokio::test]
async fn local_transport_strips_explicit_credentials() {
    use pank::transport::{self, Authentication, Transport};
    let client = reqwest::Client::new();
    let names = [
        "aUtHoRiZaTiOn",
        "Proxy-Authorization",
        "X-Api-Key",
        "Cookie",
        "ChatGPT-Account-Id",
        "X-Fixture-Key",
    ];
    let mut headers: Vec<_> = names
        .iter()
        .map(|name| (name.to_string(), "fixture".to_owned()))
        .collect();
    headers.push(("accept".to_owned(), "text/event-stream".to_owned()));
    let settings = Transport {
        authentication: Authentication::Header {
            name: "x-fixture-key".to_owned(),
            variable: "UNSET_FIXTURE".to_owned(),
        },
        endpoint: "https://fixture.invalid".to_owned(),
        headers,
        session_headers: Vec::new(),
    };
    let result = transport::headers(&client, &settings, true, false)
        .await
        .expect("local headers");
    assert_eq!(result.len(), 1);
    assert!(result.contains_key("accept"));
}

async fn provider_endpoint(provider: &provider::Provider) -> String {
    let selected = Some(provider);
    let mut adapter = pank::runtime::adapter_policy(selected)
        .await
        .expect("policy");
    let transport = pank::runtime::transport(&mut adapter, provider).expect("transport");
    transport.endpoint
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shortcut_queue_respects_selection_and_conversation_boundaries() {
    if let Some(home) = std::env::var_os("PANK_TEST_HOME") {
        let config = std::path::PathBuf::from(home).join(".config/pank");
        shortcut_queue(&config).await;
        return;
    }
    let id = std::process::id();
    let home = std::env::temp_dir().join(format!("shortcuts-{id}"));
    let config = home.join(".config/pank");
    tokio::fs::create_dir_all(&config).await.expect("config");
    let binary = std::env::current_exe().expect("binary");
    let name = "shortcut_queue_respects_selection_and_conversation_boundaries";
    let result = process::Command::new(binary)
        .args(["--exact", name, "--nocapture"])
        .env("HOME", &home)
        .env("PANK_TEST_HOME", &home)
        .env_remove("PANK_CONFIG_DIR")
        .env_remove("PANK_EXTENSIONS_DIR")
        .env_remove("CODEX_HOME")
        .kill_on_drop(true)
        .output()
        .await
        .expect("child");
    tokio::fs::remove_dir_all(home).await.expect("cleanup");
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(result.status.success(), "{stderr}");
}

async fn shortcut_queue(root: &std::path::Path) {
    use pank::extensions;
    let worker = std::path::Path::new(env!("CARGO_BIN_EXE_pank"));
    pank::runtime::initialize(worker);
    let mut settings = extensions::settings_in(root).await.expect("settings");
    let initial = extensions::select(&mut settings, "thinking-up", true).expect_err("initial");
    assert_eq!(initial.to_string(), "Wait for the configuration to load");
    extensions::refresh(&mut settings).await;
    let original = extensions::active(&settings);
    extensions::select(&mut settings, "thinking-down", true).expect("first");
    extensions::select(&mut settings, "thinking-up", true).expect("queued");
    extensions::select(&mut settings, "preset", true).expect("queued preset");
    for action in ["fast", "choose:0"] {
        let busy = extensions::select(&mut settings, action, true).expect_err("busy");
        assert_eq!(busy.to_string(), "A model action is already running");
    }
    extensions::new_conversation(&mut settings);
    assert!(!extensions::loading(&settings));
    assert_eq!(extensions::active(&settings), original);
    extensions::select(&mut settings, "fast-usage", true).expect("invalid usage");
    extensions::select(&mut settings, "thinking-up", true).expect("queued");
    let event = extensions::settings_changed(&mut settings).await;
    let reason = if let extensions::SettingsEvent::Failed(error) = event {
        error.to_string()
    } else {
        "The selection did not fail".to_owned()
    };
    assert!(reason.contains("Use /fast without arguments"), "{reason}");
    assert!(!extensions::loading(&settings));
    assert_eq!(extensions::active(&settings), original);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn provider_revisions_follow_accepted_configuration() {
    use pank::extensions;
    let worker = std::path::Path::new(env!("CARGO_BIN_EXE_pank"));
    pank::runtime::initialize(worker);
    let server = net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = server.local_addr().expect("address").port();
    let root = std::env::temp_dir().join(format!("revisions-{port}"));
    let directory = root.join("providers");
    tokio::fs::create_dir_all(&directory)
        .await
        .expect("directory");
    let codex = directory.join("codex.gleam");
    let openai = directory.join("openai.gleam");
    let source = include_str!("fixtures/provider.gleam");
    tokio::fs::write(&codex, source).await.expect("override");
    let mut settings = extensions::settings_in(&root).await.expect("settings");
    extensions::refresh(&mut settings).await;
    let first = extensions::active(&settings);
    let original = provider_endpoint(&first).await;
    assert!(original.contains("fixture.invalid"));
    for denied in [
        source.replace("p.Anonymous", "p.Chatgpt"),
        source
            .replace("p.Anonymous", "p.Bearer(\"OPENAI_API_KEY\")")
            .replace("fixture.invalid", "api.openai.com"),
        source
            .replace("p.Anonymous", "p.Chatgpt")
            .replace("https://fixture.invalid", "http://chatgpt.com"),
        source
            .replace("p.Anonymous", "p.Chatgpt")
            .replace("fixture.invalid", "chatgpt.com")
            .replace("\"\",", "\"https://fixture.invalid/status\","),
    ] {
        tokio::fs::write(&codex, denied).await.expect("edit");
        extensions::refresh(&mut settings).await;
        let error = extensions::error(&settings).expect("denied");
        assert!(
            error.contains("endpoint or credential not permitted"),
            "{error}"
        );
    }
    let edited = source.replace("fixture.invalid", "edited.invalid");
    tokio::fs::write(&codex, edited).await.expect("edit");
    tokio::fs::write(&openai, "invalid").await.expect("invalid");
    extensions::refresh(&mut settings).await;
    let diagnostic = extensions::error(&settings).expect("rejected");
    assert!(diagnostic.contains("openai.gleam"));
    let retained = extensions::active(&settings);
    assert_eq!(provider_endpoint(&retained).await, original);
    tokio::fs::remove_file(&openai).await.expect("remove");
    extensions::refresh(&mut settings).await;
    let updated = extensions::active(&settings);
    assert!(provider_endpoint(&updated).await.contains("edited.invalid"));
    assert_eq!(provider_endpoint(&first).await, original);
    tokio::fs::remove_file(&codex).await.expect("remove");
    extensions::refresh(&mut settings).await;
    let bundled = extensions::active(&settings);
    let endpoint = provider_endpoint(&bundled).await;
    assert!(endpoint.contains("chatgpt.com"));
    tokio::fs::write(&codex, "invalid").await.expect("invalid");
    extensions::refresh(&mut settings).await;
    assert!(extensions::error(&settings).is_some());
    let current = extensions::active(&settings);
    assert_eq!(provider_endpoint(&current).await, endpoint);
    tokio::fs::remove_file(&codex).await.expect("remove");
    tokio::fs::write(openai, "invalid").await.expect("invalid");
    extensions::refresh(&mut settings).await;
    assert!(extensions::error(&settings).is_some());
    let selected = extensions::active(&settings);
    let mut conversation = Conversation::default();
    let client = reqwest::Client::new();
    let local = Some(port);
    let (sender, _receiver) = mpsc::channel(16);
    let turn = chat::send(
        WINDOW,
        &client,
        local,
        &selected,
        &mut conversation,
        &sender,
    );
    let mock = async {
        let (socket, _, _) = capture(&server).await;
        respond(socket, "usable").await;
    };
    let ((), result) = tokio::join!(mock, turn);
    result.expect("codex turn");
    tokio::fs::remove_dir_all(root).await.expect("cleanup");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nonterminal_completion_never_commits_partial_output() {
    let worker = std::path::Path::new(env!("CARGO_BIN_EXE_pank"));
    pank::runtime::initialize(worker);
    let server = net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = server.local_addr().expect("address").port();
    let local = Some(port);
    let client = reqwest::Client::new();
    let provider = provider::preset("codex/test:low").expect("provider");
    let mut conversation = Conversation::default();
    let (sender, mut receiver) = mpsc::channel(16);
    let turn = chat::send(
        WINDOW,
        &client,
        local,
        &provider,
        &mut conversation,
        &sender,
    );
    let mock = async {
        let (mut socket, _, _) = capture(&server).await;
        let delta = serde_json::json!({"type":"response.output_text.delta","delta":"partial"});
        let end = serde_json::json!({"type":"response.completed","response":{"status":"in_progress","output":[{"role":"assistant","content":"partial"}]}});
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {delta}\n\ndata: {end}\n\n"
        );
        let bytes = response.as_bytes();
        socket.write_all(bytes).await.expect("reply");
    };
    let ((), result) = tokio::join!(mock, turn);
    result.expect_err("nonterminal response");
    drop(sender);
    let mut discarded = Vec::new();
    while let Some(update) = receiver.recv().await {
        if let chat::Update::Discarded(text) = update {
            discarded.extend(text);
        }
    }
    assert_eq!(discarded, ["partial"]);
    assert_eq!(conversation.history.len(), 0);
}

async fn chat_table(server: &net::TcpListener) {
    let (mut socket, data, _) = capture(server).await;
    assert!(
        data.get("input")
            .expect("history")
            .to_string()
            .contains("overridden")
    );
    assert!(
        data.get("tools")
            .expect("tools")
            .as_array()
            .expect("schemas")
            .len()
            > 1
    );
    socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {\"type\":\"fixture.text\",\"fragment\":\"chat feedback\\n| Task | State |\\n\"}\n\ndata: {\"type\":\"fixture.text\",\"fragment\":\"| :- | -: |\\n| live | ok |\\n\\n**[Pank](https://pank.jruz.mini)** *[Docs](https://example.org/a(b))* http://example.org/plain.\\n`https://example.org/literal`\\n```\\nhttps://example.org/fenced\\n```\"}\n\ndata: {\"type\":\"response.completed\",\"response\":{\"output\":[]}}\n\n").await.expect("chat feedback");
}

fn child_call(name: &str, id: &str, arguments: &serde_json::Value) -> serde_json::Value {
    serde_json::json!({"type":"function_call","name":name,"call_id":id,"arguments":arguments.to_string()})
}

async fn worker_plan(project: &std::path::Path) {
    let file = project.join("PLAN.md");
    let plan = "## Phase 1: Build\n## Phase 2: Review\n## Phase 3: Test\n## Phase 4: Check";
    tokio::fs::write(file, plan).await.expect("worker plan");
}

fn spawn_phase(id: &str, role: &str, phase: u32) -> serde_json::Value {
    let args = serde_json::json!({"role":role,"phase":phase});
    child_call("subagents_spawn", id, &args)
}

async fn delegation(server: &net::TcpListener, smoke: bool) {
    let (mut socket, parent, _) = capture(server).await;
    let prompt = parent
        .get("instructions")
        .and_then(serde_json::Value::as_str)
        .expect("prompt");
    assert!(prompt.contains("Main fixture"));
    assert!(!prompt.contains("fixture-global-pank"));
    assert!(!prompt.contains("fixture-resumed"));
    assert!(!prompt.contains("Build fixture"));
    let tools = parent
        .get("tools")
        .and_then(serde_json::Value::as_array)
        .expect("tools");
    assert!(!tools.iter().any(|tool| matches!(
        tool.get("name").and_then(serde_json::Value::as_str),
        Some("subagents" | "subagents_wait")
    )));
    for (name, required) in [
        ("subagents_spawn", serde_json::json!(["phase", "role"])),
        ("subagents_list", serde_json::json!([])),
        ("subagents_steer", serde_json::json!(["id", "message"])),
        ("subagents_terminate", serde_json::json!(["id"])),
    ] {
        let schema = tools
            .iter()
            .find(|schema| schema.get("name").and_then(serde_json::Value::as_str) == Some(name))
            .expect("delegation tool");
        assert_eq!(schema.get("strict"), Some(&serde_json::Value::Bool(false)));
        assert_eq!(schema.pointer("/parameters/required"), Some(&required));
    }
    let builder = spawn_phase("a", "builder", 1);
    let calls = if smoke {
        vec![builder]
    } else {
        vec![
            builder,
            spawn_phase("b", "reviewer", 2),
            spawn_phase("invalid", "missing", 3),
        ]
    };
    let completed = serde_json::json!({"type":"response.completed","response":{"output":calls}});
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {completed}\n\n"
    );
    let bytes = response.as_bytes();
    socket.write_all(bytes).await.expect("delegation");
}
async fn restricted_review(server: &net::TcpListener, mut socket: net::TcpStream) {
    let write = serde_json::json!({"type":"function_call","name":"write","call_id":"blocked","arguments":"{\"path\":\"forbidden.txt\",\"content\":\"blocked\"}"});
    let spawn = serde_json::json!({"type":"function_call","name":"subagents_spawn","call_id":"recursive","arguments":"{}"});
    let mut calls = vec![write, spawn];
    for index in 1_u8..=11 {
        let path = format!("review-probe-{index:02}");
        let args = serde_json::json!({"path":path}).to_string();
        let call = serde_json::json!({"type":"function_call","name":"read","call_id":path,"arguments":args});
        calls.push(call);
    }
    let event = serde_json::json!({"type":"response.completed","response":{"output":calls}});
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {event}\n\n"
    );
    let bytes = response.as_bytes();
    socket.write_all(bytes).await.expect("blocked calls");
    let (mut next, body, _) = capture(server).await;
    let history = body.get("input").expect("input").to_string();
    assert!(history.contains("unknown tool write"));
    assert!(history.contains("unknown tool subagents_spawn"));
    next.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"result-b\"}\n\ndata: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":300000},\"output\":[{\"role\":\"assistant\",\"content\":\"result-b\"}]}}\n\n").await.expect("context boundary");
}

fn verify_role(body: &serde_json::Value) {
    let tools = body
        .get("tools")
        .and_then(serde_json::Value::as_array)
        .expect("tools");
    let names = tools
        .iter()
        .map(|tool| {
            tool.get("name")
                .and_then(serde_json::Value::as_str)
                .expect("name")
        })
        .collect::<Vec<_>>();
    let prompt = body
        .get("instructions")
        .and_then(serde_json::Value::as_str)
        .expect("prompt");
    assert!(!prompt.contains("Main fixture"));
    if body.get("model").expect("model") == "builder-model" {
        assert!(prompt.contains("fixture-global-pank"));
        assert!(prompt.contains("fixture-resumed"));
        assert!(prompt.contains("Build fixture"));
        assert_eq!(names, ["edit", "read"]);
    } else {
        assert!(!prompt.contains("fixture-global-pank"));
        assert!(!prompt.contains("fixture-shadowed"));
        assert!(prompt.ends_with("fixture-resumed"));
        assert_eq!(body.get("model").expect("model"), "review-model");
        assert!(prompt.contains("Review task"));
        assert_eq!(names, ["read"]);
    }
}

async fn wait_for_terminal(marker: &str) {
    let home = std::env::var_os("PANK_TEST_HOME").expect("fixture home");
    let release = std::path::PathBuf::from(home).join(marker);
    let deadline = std::time::Duration::from_secs(120);
    tokio::time::timeout(deadline, async {
        while !release.exists() {
            let interval = std::time::Duration::from_millis(25);
            tokio::time::sleep(interval).await;
        }
    })
    .await
    .expect(marker);
}

async fn smoke_test(server: &net::TcpListener) {
    delegation(server, true).await;
    let (first, body, _) = capture(server).await;
    let (second, next, _) = capture(server).await;
    let (worker, parent) = if body.get("model").expect("model") == "builder-model" {
        verify_role(&body);
        (first, second)
    } else {
        verify_role(&next);
        (second, first)
    };
    respond(parent, "delegated").await;
    wait_for_terminal("worker-release").await;
    respond(worker, "smoke result").await;
    let (reply, request, _) = capture(server).await;
    let input = request.get("input").expect("input").to_string();
    assert_eq!(input.matches("smoke result").count(), 1);
    assert!(!input.contains("draft-recovery"));
    let home = std::env::var_os("PANK_TEST_HOME").expect("fixture home");
    let marker = std::path::PathBuf::from(home).join("notice-resumed");
    tokio::fs::write(marker, "").await.expect("notice marker");
    wait_for_terminal("draft-submitted").await;
    respond(reply, "notice received").await;
    let (continuation, continued, _) = capture(server).await;
    let history = continued.get("input").expect("input").to_string();
    assert_eq!(history.matches("smoke result").count(), 1);
    assert_eq!(history.matches("draft-recovery").count(), 1);
    respond(continuation, "delegation complete").await;
}

fn verify_fast(model: &str, body: &serde_json::Value) {
    let effort = body.pointer("/reasoning/effort").expect("effort");
    let tier = body.get("service_tier");
    match model {
        "review-model" => {
            verify_role(body);
            assert_eq!(effort, "high");
            assert!(tier.is_none());
        }
        "gpt-6-luna" => {
            let tools = body
                .get("tools")
                .and_then(serde_json::Value::as_array)
                .expect("tools");
            let names = tools
                .iter()
                .filter_map(|tool| tool.get("name")?.as_str())
                .collect::<Vec<_>>();
            assert_eq!(names, ["read", "sessions_read"]);
            assert_eq!(effort, "medium");
            assert_eq!(tier.expect("Fast"), "priority");
        }
        _ => {
            assert_eq!(model, "gpt-6-sol");
            assert_eq!(effort, "low");
            assert!(tier.is_none());
            let history = body.get("input").expect("input").to_string();
            assert!(history.contains("Fast unavailable for gpt-reserve"));
            assert!(history.contains("Remove (fast #t)"));
        }
    }
}

async fn staggered_workers(server: &net::TcpListener) {
    wait_for_terminal("input-checked").await;
    let (mut socket, _, _) = capture(server).await;
    let calls = ["unsupported", "builder", "reviewer"].map(|role| spawn_phase(role, role, 1));
    let completed = serde_json::json!({"type":"response.completed","response":{"output":calls}});
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {completed}\n\n"
    );
    let bytes = response.as_bytes();
    socket.write_all(bytes).await.expect("spawn workers");
    let mut connections = std::collections::BTreeMap::new();
    for _ in 0_u8..3 {
        let (connection, body, _) = capture(server).await;
        let model = body
            .get("model")
            .and_then(serde_json::Value::as_str)
            .expect("model")
            .to_owned();
        verify_fast(&model, &body);
        connections.insert(model, connection);
    }
    let builder = connections.remove("gpt-6-luna").expect("builder");
    let reviewer = connections.remove("review-model").expect("reviewer");
    let (_, parent) = connections.pop_first().expect("parent");
    respond(parent, "both delegated").await;
    wait_for_terminal("first-release").await;
    respond(builder, "builder result").await;
    let (mut notice, body, _) = capture(server).await;
    let input = body.get("input").expect("first notice").to_string();
    assert!(input.contains("builder result"));
    notice.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"one still running\"}\n\n").await.expect("first notice");
    assert_eq!(notice.read(&mut [0]).await.expect("cancel notice"), 0);
    wait_for_terminal("second-release").await;
    respond(reviewer, "reviewer result").await;
    let (last, settled, _) = capture(server).await;
    let history = settled.get("input").expect("second notice").to_string();
    assert!(history.contains("reviewer result"));
    respond(last, "both settled").await;
}

async fn workers(server: &net::TcpListener) {
    delegation(server, false).await;
    let mut children = Vec::new();
    for _ in 0_u8..4 {
        let (mut connection, body, _) = capture(server).await;
        if body
            .get("tools")
            .expect("tools")
            .to_string()
            .contains("subagents")
        {
            let delivered = body.get("input").expect("parent input").to_string();
            assert!(delivered.contains("Unknown subagent role: missing"));
            if delivered.contains("Message queued for subagent") {
                respond(connection, "delegated").await;
            } else {
                let session = child::session(&body, "a");
                let args = serde_json::json!({"id":session,"message":"change-a"});
                let steer = child_call("subagents_steer", "s", &args);
                let event =
                    serde_json::json!({"type":"response.completed","response":{"output":[steer]}});
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {event}\n\n"
                );
                let bytes = response.as_bytes();
                connection.write_all(bytes).await.expect("steer");
            }
            continue;
        }
        verify_role(&body);
        children.push((connection, body));
    }
    let [(left, first), (right, second)] = children.try_into().expect("two children");
    let task_a = serde_json::json!([{"role":"user","content":BUILD}]);
    let task_b = serde_json::json!([{"role":"user","content":REVIEW}]);
    let (alpha, beta) = if first.get("input") == Some(&task_a) {
        assert_eq!(second.get("input"), Some(&task_b));
        (left, right)
    } else {
        assert_eq!(first.get("input"), Some(&task_b));
        assert_eq!(second.get("input"), Some(&task_a));
        (right, left)
    };
    wait_for_terminal("worker-release").await;
    respond(alpha, "partial-a").await;
    let expected = serde_json::json!([{"role":"user","content":BUILD},{"role":"assistant","content":"partial-a"},{"role":"user","content":"change-a"}]);
    answer(server, &expected, "result-a").await;
    recover_provider(server).await;
    restricted_review(server, beta).await;
    rollback_notice(server).await;
    verify_retry(server).await;
}

async fn verify_retry(server: &net::TcpListener) {
    let (last, final_body, _) = capture(server).await;
    assert!(
        final_body
            .get("input")
            .expect("input")
            .to_string()
            .contains("result-b")
    );
    let delivered = final_body.get("input").expect("final input").to_string();
    let draft = serde_json::json!({"role":"user","content":"draft-recovery"});
    let history = final_body
        .get("input")
        .and_then(serde_json::Value::as_array)
        .expect("parent history");
    assert_eq!(history.iter().filter(|item| **item == draft).count(), 1);
    assert_eq!(delivered.matches("result-a").count(), 1);
    assert_eq!(delivered.matches("result-b").count(), 1);
    assert_eq!(delivered.matches("notice steering").count(), 1);
    assert!(!delivered.contains("discard this reply"));
    respond(last, "reviewed both").await;
}

async fn rollback_notice(server: &net::TcpListener) {
    let (mut socket, parent, _) = capture(server).await;
    assert!(
        parent
            .get("input")
            .expect("notice")
            .to_string()
            .contains("result-b")
    );
    socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"notice ready\"}\n\n").await.expect("ready");
    wait_for_terminal("notice-steered").await;
    socket.write_all(b"data: {\"type\":\"response.completed\",\"response\":{\"output\":[{\"role\":\"assistant\",\"content\":\"discard this reply\"}]}}\n\n").await.expect("complete");
    let (mut next, body, _) = capture(server).await;
    let input = body
        .get("input")
        .and_then(serde_json::Value::as_array)
        .expect("continued");
    assert_eq!(
        input.last(),
        Some(&serde_json::json!({"role":"user","content":"notice steering"}))
    );
    next.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"cancel notice\"}\n\n").await.expect("cancel");
    assert_eq!(next.read(&mut [0]).await.expect("cancel"), 0);
}

async fn recover_provider(server: &net::TcpListener) {
    let (socket, parent, _) = capture(server).await;
    let input = parent.get("input").expect("parent input");
    assert_eq!(input.to_string().matches("result-a").count(), 1, "{input}");
    wait_for_terminal("draft-submitted").await;
    let id = child::session(&parent, "a");
    close_first(server, socket, id).await;
}

async fn close_first(server: &net::TcpListener, mut socket: net::TcpStream, id: &str) {
    let args = serde_json::json!({"id":id});
    let call = child_call("subagents_terminate", "close", &args);
    let event = serde_json::json!({"type":"response.completed","response":{"output":[call]}});
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {event}\n\n"
    );
    let bytes = response.as_bytes();
    socket.write_all(bytes).await.expect("close first");
    let (next, body, _) = capture(server).await;
    let history = body.get("input").expect("input").to_string();
    let terminated = format!("Subagent {id} terminated.");
    assert!(history.contains(&terminated));
    assert_eq!(history.matches("draft-recovery").count(), 1);
    assert_eq!(history.matches("result-a").count(), 1);
    respond(next, "reviewed first").await;
}

async fn stream_workers(
    server: &net::TcpListener,
) -> (net::TcpStream, serde_json::Value, Vec<net::TcpStream>) {
    let mut pending = Vec::new();
    let mut parent = None;
    for _ in 0_u8..3 {
        let (mut connection, body, _) = capture(server).await;
        if body.get("model").expect("model") == "builder-model" {
            let assignment = body
                .pointer("/input/0/content")
                .and_then(serde_json::Value::as_str)
                .expect("message");
            let (heading, _) = assignment.split_once(':').expect("phase title");
            let id = heading.trim_start_matches("## ");
            let data = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {{\"type\":\"response.output_text.delta\",\"delta\":\"interrupted-{id}\"}}\n\n"
            );
            let bytes = data.as_bytes();
            connection.write_all(bytes).await.expect("partial");
            pending.push(connection);
        } else {
            parent = Some((connection, body));
        }
    }
    let (connection, body) = parent.expect("parent");
    (connection, body, pending)
}

async fn cancellation_probe(server: &net::TcpListener) {
    let (mut socket, retry, _) = capture(server).await;
    let input = retry.get("input").expect("history").to_string();
    assert_eq!(input.matches("result-b").count(), 1);
    assert_eq!(input.matches("reviewed both").count(), 1);
    let first = [
        spawn_phase("first", "builder", 1),
        spawn_phase("second", "builder", 2),
    ];
    let first_event = serde_json::json!({"type":"response.completed","response":{"output":first}});
    let data = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {first_event}\n\n"
    );
    let start = data.as_bytes();
    socket.write_all(start).await.expect("first pair");
    let (mut parent, roster, _first_streams) = stream_workers(server).await;
    wait_for_terminal("allow-close").await;
    let terminate = |key: &str| {
        let id = child::session(&roster, key);
        let args = serde_json::json!({"id":id});
        let call_id = format!("close-{key}");
        child_call("subagents_terminate", &call_id, &args)
    };
    let calls = [
        terminate("first"),
        terminate("second"),
        child_call("subagents_list", "empty", &serde_json::json!({})),
        spawn_phase("esc-one", "builder", 3),
        spawn_phase("esc-two", "builder", 4),
    ];
    let event = serde_json::json!({"type":"response.completed","response":{"output":calls}});
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {event}\n\n"
    );
    let bytes = response.as_bytes();
    parent.write_all(bytes).await.expect("delegation");
    let (connection, body, _second_streams) = stream_workers(server).await;
    let report = body.get("input").expect("input").to_string();
    for key in ["first", "second"] {
        let session = child::session(&roster, key);
        let notice = format!("Subagent {session} terminated.");
        assert_eq!(report.matches(&notice).count(), 1);
    }
    assert!(report.contains("No subagents."));
    respond(connection, "bulk cancellation ready").await;
    let (confirm, _, _) = capture(server).await;
    respond(confirm, "cancel confirmed").await;
}

async fn capture_parent(
    server: &net::TcpListener,
    pending: &mut Vec<net::TcpStream>,
) -> (net::TcpStream, serde_json::Value, String) {
    loop {
        let request = capture(server).await;
        if request.1.get("model").expect("model") != "builder-model" {
            return request;
        }
        pending.push(request.0);
    }
}

async fn background_request(server: &net::TcpListener) {
    let (mut socket, parent, _) = capture(server).await;
    let items = parent
        .get("input")
        .expect("input")
        .as_array()
        .expect("input");
    assert_eq!(
        items.last().expect("job").get("content").expect("content"),
        "job probe"
    );
    let args = serde_json::json!({"commands":[{"command":"until test -f release-success; do sleep .01; done; printf job-output"}]}).to_string();
    let call = serde_json::json!({"type":"function_call","name":"background_start","call_id":"job","arguments":args});
    let sleeper = serde_json::json!({"commands":[{"command":"sleep 60"}]}).to_string();
    let long = serde_json::json!({"type":"function_call","name":"background_start","call_id":"sleep","arguments":sleeper});
    let batch = serde_json::json!({"commands":[{"command":"until test -f release-failure; do sleep .01; done; exit 1"}]}).to_string();
    let failure = serde_json::json!({"type":"function_call","name":"background_start","call_id":"batch","arguments":batch});
    let worker = spawn_phase("with-jobs", "builder", 1);
    let completed = serde_json::json!({"type":"response.completed","response":{"output":[worker,call,long,failure]}});
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {completed}\n\n"
    );
    let bytes = response.as_bytes();
    socket.write_all(bytes).await.expect("job request");
    let mut pending = Vec::new();
    let (next, _, _) = capture_parent(server, &mut pending).await;
    tokio::fs::write("release-success", "")
        .await
        .expect("release successful job");
    wait_for_terminal("success-delivered").await;
    respond(next, "jobs started").await;
    let (success, continuation, _) = capture_parent(server, &mut pending).await;
    respond(success, "handled success").await;
    failure_notice(server, &mut pending).await;
    wait_for_terminal("launch-worker-server").await;
    let mut child = if let Some(connection) = pending.pop() {
        connection
    } else {
        let (connection, body, _) = capture(server).await;
        assert_eq!(body.get("model"), Some(&serde_json::json!("builder-model")));
        connection
    };
    let server_job = serde_json::json!({"type":"response.completed","response":{"output":[long]}});
    worker_server(server, &mut child, &server_job).await;
    let (mut stalled_socket, stalled, _) = capture_parent(server, &mut pending).await;
    let reports = continuation.to_string();
    assert_eq!(reports.matches("Background job 1 finished").count(), 1);
    assert!(!reports.contains("Background job 3 finished"));
    let replacement = stalled.get("input").expect("new conversation").to_string();
    assert!(!replacement.contains("Background job 3 finished"));
    assert!(!replacement.contains("Background job 1 finished"));
    assert!(!replacement.contains("Background job 4"));
    assert_eq!(
        stalled
            .pointer("/input/0/content")
            .and_then(serde_json::Value::as_str),
        Some("hang")
    );
    stalled_tool(&mut stalled_socket).await;
}

async fn failure_notice(server: &net::TcpListener, pending: &mut Vec<net::TcpStream>) {
    let (wake, report, _) = capture_parent(server, pending).await;
    assert_eq!(
        report
            .to_string()
            .matches("Background job 3 finished")
            .count(),
        1
    );
    respond(wake, "handled failure").await;
}

async fn worker_server(
    server: &net::TcpListener,
    child: &mut net::TcpStream,
    server_job: &serde_json::Value,
) {
    let launch = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {server_job}\n\n"
    );
    let request = launch.as_bytes();
    child.write_all(request).await.expect("worker server");
    let (ready, body, _) = capture(server).await;
    assert!(
        body.to_string()
            .contains("Background job 4\\n\\n1. Started")
    );
    tokio::fs::write("../worker-followup", "")
        .await
        .expect("worker followup");
    wait_for_terminal("finish-under-contention").await;
    respond(ready, "worker server ready").await;
}

async fn interrupted_history(server: &net::TcpListener) {
    let (mut socket, parent, _) = capture(server).await;
    let hang = serde_json::json!({"role":"user","content":"hang"});
    let follow = serde_json::json!({"role":"user","content":"follow"});
    let cancelled_call = serde_json::json!({"type":"function_call","name":"bash","arguments":"{\"command\":\"printf ready > tool-started; sleep 30\"}","call_id":"hang"});
    let cancelled_result = serde_json::json!({"type":"function_call_output","call_id":"hang","output":"Tool cancelled"});
    assert_eq!(
        parent.get("input"),
        Some(&serde_json::json!([
            hang,
            cancelled_call,
            cancelled_result,
            follow
        ]))
    );
    let call = serde_json::json!({"type":"function_call","name":"read","call_id":"done","arguments":"{\"path\":\"example.txt\"}"});
    let event = serde_json::json!({"type":"response.completed","response":{"output":[call]}});
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {event}\n\n"
    );
    let bytes = response.as_bytes();
    socket.write_all(bytes).await.expect("read");
    drop(socket);
    let (mut stream, round, _) = capture(server).await;
    let mut history = round
        .get("input")
        .and_then(serde_json::Value::as_array)
        .expect("history")
        .clone();
    assert_eq!(history.len(), 6);
    assert_eq!(history.get(4), Some(&call));
    let output = history.last().expect("output");
    assert_eq!(
        output.get("type"),
        Some(&serde_json::json!("function_call_output"))
    );
    assert_eq!(output.get("call_id"), Some(&serde_json::json!("done")));
    assert!(output.to_string().contains("fixture-stage"));
    stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"partial-\"}\n\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"parent\"}\n\n").await.expect("partial");
    let closed = stream.read(&mut [0]).await.expect("cancel");
    assert_eq!(closed, 0);
    history.push(serde_json::json!({"role":"assistant","content":"partial-parent"}));
    history.push(serde_json::json!({"role":"user","content":"cancel steering"}));
    history.push(serde_json::json!({"role":"user","content":"failed submission"}));
    let (mut failed, continuation, _) = capture(server).await;
    assert_eq!(continuation.get("input"), Some(&serde_json::json!(history)));
    wait_for_terminal("failure-steered").await;
    history.push(serde_json::json!({"role":"user","content":"failure steering"}));
    failed
        .write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
        .await
        .expect("failure");
    history.push(serde_json::json!({"role":"user","content":"again"}));
    let (last, resumed, _) = capture(server).await;
    assert_eq!(resumed.get("input"), Some(&serde_json::json!(history)));
    respond(last, "history verified").await;
}

async fn stalled_tool(socket: &mut net::TcpStream) {
    let args = serde_json::json!({"command":"printf ready > tool-started; sleep 30"}).to_string();
    let call =
        serde_json::json!({"type":"function_call","name":"bash","call_id":"hang","arguments":args});
    let completed = serde_json::json!({"type":"response.completed","response":{"output":[call],"usage":{"input_tokens":123_456_u32}}});
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {completed}\n\n"
    );
    let bytes = response.as_bytes();
    socket.write_all(bytes).await.expect("stalled tool");
}

async fn reject(mut socket: net::TcpStream, code: &str, message: &str) {
    let body = serde_json::json!({"error":{"code":code,"message":message}});
    let response = format!(
        "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{body}"
    );
    let bytes = response.as_bytes();
    socket.write_all(bytes).await.expect("reject");
}

async fn stream_error(mut socket: net::TcpStream, event: &serde_json::Value) {
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {event}\n\n"
    );
    let bytes = response.as_bytes();
    socket.write_all(bytes).await.expect("failure");
}

async fn rejections(server: &net::TcpListener) {
    let first = serde_json::json!([{"role":"user","content":"direct prompt"}]);
    let direct = request(server, &first).await;
    reject(direct, "invalid_prompt", "Original refusal").await;
    let next = serde_json::json!([{"role":"user","content":"read file"}]);
    let tool = request(server, &next).await;
    let arguments = serde_json::json!({"path":"example.txt"});
    exa::call(tool, 1, "read", &arguments).await;
    let (socket, body, _) = capture(server).await;
    assert!(
        body.get("input")
            .expect("history")
            .to_string()
            .contains("fixture-stage")
    );
    let event = serde_json::json!({"type":"response.failed","response":{"error":{"code":"invalid_prompt","message":"Tool round refused"}}});
    stream_error(socket, &event).await;
    for failure in [
        serde_json::json!({"type":"error","message":"Missing code"}),
        serde_json::json!({"type":"error","code":"unchecked-secret","message":"Unknown code"}),
    ] {
        let (stream, _, _) = capture(server).await;
        stream_error(stream, &failure).await;
    }
    let last = serde_json::json!([{"role":"user","content":"other error"}]);
    let invalid = request(server, &last).await;
    reject(invalid, "invalid_request_error", "Unknown field").await;
}

async fn terminal_snapshots(server: &net::TcpListener, mut socket: net::TcpStream) {
    wait_for_terminal("tools-open").await;
    for (id, scope) in [(10001, "screen"), (10002, "modal")] {
        let modal = scope == "modal";
        let args = serde_json::json!({"action":"snapshot","scope":scope,"colors":modal});
        exa::call(socket, id, "ui_control", &args).await;
        let (next, result, _) = capture(server).await;
        socket = next;
        let output = result
            .get("input")
            .and_then(serde_json::Value::as_array)
            .and_then(|items| items.last())
            .and_then(|item| item.get("output"))
            .and_then(serde_json::Value::as_str)
            .expect("snapshot output");
        let frame: serde_json::Value = serde_json::from_str(output).expect("snapshot");
        let text = frame
            .get("text")
            .and_then(serde_json::Value::as_str)
            .expect("text");
        assert!(text.contains("1 Main \u{2500}\u{2500} 2 Subagents"));
        assert!(text.contains("ui_control"));
        assert!(!text.contains("snapshot"));
        assert!(!text.contains('\x1b'));
        let height = text.split('\n').count();
        assert_eq!(frame.get("height"), Some(&serde_json::json!(height)));
        assert_eq!(text.starts_with('\u{256d}'), modal);
        let colors = frame.get("colors").and_then(serde_json::Value::as_array);
        assert_eq!(colors.is_some_and(|runs| !runs.is_empty()), modal);
    }
    respond(socket, "updated").await;
}

async fn preview_turn(server: &net::TcpListener, id: usize) {
    let (request, body, _) = capture(server).await;
    let name = body
        .get("input")
        .and_then(serde_json::Value::as_array)
        .and_then(|items| items.last())
        .and_then(|item| item.get("content"))
        .and_then(serde_json::Value::as_str)
        .expect("preview request");
    let args = match name {
        "private input" => {
            wait_for_terminal("draft-visible").await;
            serde_json::json!({"action":"snapshot"})
        }
        "live tools" => serde_json::json!({"action":"open","modal":"tools"}),
        "clear" | "list" => serde_json::json!({"action":name}),
        scenario => serde_json::json!({"action":"show","scenario":scenario}),
    };
    let tool = if matches!(name, "live tools" | "private input") {
        "ui_control"
    } else {
        "debug_ui"
    };
    exa::call(request, id, tool, &args).await;
    let (response, result, _) = capture(server).await;
    let output = result
        .get("input")
        .and_then(serde_json::Value::as_array)
        .and_then(|items| items.last())
        .and_then(|item| item.get("output"))
        .and_then(serde_json::Value::as_str)
        .expect("preview result");
    if name == "list" {
        if output.contains("woodpecker.running") && output.contains("sample.pending") {
            respond(response, "catalog ready").await;
        } else {
            respond(response, "loading scenarios").await;
        }
        return;
    }
    if name == "private input" {
        assert_eq!(output, "Unsent drafts are private");
        return respond(response, "draft protected").await;
    }
    if name == "live tools" {
        let state: serde_json::Value = serde_json::from_str(output).expect("live state");
        assert_eq!(
            state,
            serde_json::json!({"modal":"tools","focus":"list","fullscreen":false,"state":{"page":"main","expanded":false}})
        );
        return terminal_snapshots(server, response).await;
    }
    assert_eq!(output, "Preview updated");
    respond(response, "updated").await;
}

async fn previews(server: &net::TcpListener) {
    preview_turn(server, 10).await;
    preview_turn(server, 11).await;
    for (id, scenario) in [
        ("incoming", "messenger.incoming"),
        ("running", "woodpecker.running"),
    ] {
        let (mut socket, body, _) = capture(server).await;
        let input = body.get("input").expect("input").to_string();
        assert!(!input.contains("Ready for review"));
        assert!(!input.contains("display_badges"));
        let args = serde_json::json!({"action":"show","scenario":scenario});
        let call = child_call("debug_ui", id, &args);
        let event = serde_json::json!({"type":"response.completed","response":{"output":[call]}});
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {event}\n\n"
        );
        let bytes = response.as_bytes();
        socket.write_all(bytes).await.expect("preview");
    }
    let (socket, body, _) = capture(server).await;
    let input = body.get("input").expect("input").to_string();
    assert_eq!(input.matches("Preview updated").count(), 4);
    assert!(!input.contains("Ready for review"));
    assert!(!input.contains("display_badges"));
    respond(socket, "later live output").await;
    preview_turn(server, 12).await;
    for (id, expected, reply) in [
        (
            1,
            "Statusline error: Unknown module at line 1, column 1",
            "fault detected",
        ),
        (2, "Active errors: none", "recovery detected"),
    ] {
        let (request, _, _) = capture(server).await;
        let args = serde_json::json!({});
        exa::call(request, id, "debug_errors", &args).await;
        let (response, diagnostics, _) = capture(server).await;
        let output = diagnostics
            .pointer("/input")
            .and_then(serde_json::Value::as_array)
            .and_then(|items| items.last())
            .expect("tool result");
        assert_eq!(
            output.get("output").and_then(serde_json::Value::as_str),
            Some(expected)
        );
        respond(response, reply).await;
    }
}

async fn fixture(server: &net::TcpListener, scenario: &str) {
    if scenario == "previews" {
        return previews(server).await;
    }
    match scenario {
        "rejections" => rejections(server).await,
        "presets" => presets::fixture(server).await,
        "cache" => cache::fixture(server).await,
        "context" => turns::fixture(server).await,
        "handoff" => handoff::fixture(server).await,
        "reference" => reference::fixture(server).await,
        "resume" => resume::fixture(server).await,
        "tools" => progress::fixture(server).await,
        _ => scripted(server, scenario).await,
    }
}

async fn nested_interrupt(server: &net::TcpListener) {
    let (mut stalled, _, _) = capture(server).await;
    let source = "await Promise.all([tools.bash({command:'printf ready > nested-started; sleep 60'}),tools.read({path:'example.txt'}),tools.background_list({}),tools.grep({pattern:'fixture-stage'})])";
    let args = serde_json::json!({"paths":[],"source":source}).to_string();
    let call = serde_json::json!({"type":"function_call","name":"codemode","call_id":"nested","arguments":args});
    let completed = serde_json::json!({"type":"response.completed","response":{"output":[call]}});
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {completed}\n\n"
    );
    let bytes = response.as_bytes();
    stalled.write_all(bytes).await.expect("concurrent tools");
    drop(stalled);
    let (final_socket, body, _) = capture(server).await;
    let history = body.get("input").expect("history").to_string();
    assert_eq!(history.matches("Tool cancelled").count(), 2);
    respond(final_socket, "nested cancellation verified").await;
}

async fn launch_job(server: &net::TcpListener, id: usize, expected: &str) {
    let (request, _, _) = capture(server).await;
    let args = serde_json::json!({"commands":[{"command":"fixture"}]});
    exa::call(request, id, "background_start", &args).await;
    let (next, body, _) = capture(server).await;
    let output = messenger::latest(&body);
    assert!(output.contains(expected), "{output}");
    respond(next, "launch verified").await;
}

async fn scripted(server: &net::TcpListener, scenario: &str) {
    if scenario == "performance" {
        let (mut socket, _, _) = capture(server).await;
        socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"waiting\"}\n\n").await.expect("stream");
        socket.read_exact(&mut [0]).await.expect_err("disconnect");
        return;
    }
    if scenario == "command-output" {
        launch_job(server, 1, "Background job 1").await;
        return;
    }
    if scenario == "interrupt" {
        launch_job(server, 1, "fixture job started").await;
        let (mut socket, body, _) = capture(server).await;
        assert_eq!(
            body.pointer("/input/0/content"),
            Some(&serde_json::json!("hang"))
        );
        stalled_tool(&mut socket).await;
        interrupted_history(server).await;
        nested_interrupt(server).await;
        return;
    }
    if scenario == "notice" {
        rollback_notice(server).await;
        let (socket, body, _) = capture(server).await;
        let history = body.get("input").expect("retry").to_string();
        for marker in ["notice steering", "result-b"] {
            assert_eq!(history.matches(marker).count(), 1);
        }
        assert!(!history.contains("discard this reply"));
        respond(socket, "reviewed both").await;
        return;
    }
    if scenario == "subagents" {
        staggered_workers(server).await;
        return;
    }
    if scenario == "delegation" {
        launch_job(server, 1, "Background job 1").await;
        handoffs(server).await;
        smoke_test(server).await;
        return;
    }
    conversation_fixture(server, scenario).await;
}

async fn reference_request(server: &net::TcpListener, jobs: &str) -> (net::TcpStream, String) {
    let (socket, body, _) = capture(server).await;
    let items = body
        .get("input")
        .and_then(serde_json::Value::as_array)
        .expect("input");
    assert_eq!(items.len(), 1, "expected only a reference: {items:?}");
    let pointer = items.first().expect("reference");
    assert_eq!(pointer.get("role"), Some(&serde_json::json!("user")));
    assert!(pointer.get("inline_context").is_none());
    let text = pointer
        .get("content")
        .and_then(serde_json::Value::as_str)
        .expect("reference");
    assert!(text.starts_with("Continue the previous conversation."));
    assert!(text.lines().any(|line| line == jobs), "{text}");
    let id = handoff::session(text).to_owned();
    (socket, id)
}

async fn handoffs(server: &net::TcpListener) {
    let (mut cancelled, original) = reference_request(server, "Running job IDs: 1").await;
    let marker = format!("reference-{original}");
    wait_for_terminal(&marker).await;
    cancelled.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"cancel continuation\"}\n\n").await.expect("stream");
    let closed = cancelled.read(&mut [0]).await.expect("disconnect");
    assert_eq!(closed, 0);
    let (pending, id) = reference_request(server, "Running job IDs: 1").await;
    assert_eq!(id, original);
    wait_for_terminal("continuation-steered").await;
    respond(pending, "continuation answer").await;
    let (steered, body, _) = capture(server).await;
    let messages = body.get("input").expect("steering").to_string();
    assert_eq!(messages.matches("change direction").count(), 1);
    let entries = body
        .get("input")
        .and_then(serde_json::Value::as_array)
        .expect("messages");
    let (page, rest) = entries.split_first().expect("recovery page");
    assert!(page.to_string().contains("## Conversation"));
    assert!(
        !rest
            .iter()
            .any(|entry| entry.to_string().contains("cancel continuation"))
    );
    respond(steered, "unrelated answer").await;
    launch_job(server, 2, "Background job 2").await;
    let (manual, manual_id) = reference_request(server, "Running job IDs: 1, 2").await;
    assert_eq!(manual_id, original);
    let home = std::env::var_os("PANK_TEST_HOME").expect("fixture home");
    let release = std::path::PathBuf::from(home).join("release-job");
    tokio::fs::write(release, "").await.expect("release job");
    wait_for_terminal("job-completed").await;
    respond(manual, "manual handoff resumed").await;
    transferred_job(server).await;
    automatic_handoff(server, &original).await;
}

async fn transferred_job(server: &net::TcpListener) {
    let (wake, report, _) = capture(server).await;
    assert_eq!(
        report.pointer("/input/2/role"),
        Some(&serde_json::json!("developer"))
    );
    assert!(
        report
            .pointer("/input/2/content")
            .and_then(serde_json::Value::as_str)
            .expect("transferred job notice")
            .starts_with("Background job 2 finished\n")
    );
    respond(wake, "handled transferred job").await;
}

async fn automatic_handoff(server: &net::TcpListener, original: &str) {
    let (mut initiator, body, _) = capture(server).await;
    let history = body.get("input").expect("working history").to_string();
    for message in [
        original,
        "manual handoff resumed",
        "handled transferred job",
        "transfer",
    ] {
        assert!(history.contains(message), "{history}");
    }
    wait_for_terminal("automatic-handoff").await;
    let commentary = serde_json::json!({"role":"assistant","phase":"commentary","content":"Preparing the next session"});
    let action =
        serde_json::json!({"role":"assistant","phase":"final_answer","content":"/handoff"});
    let complete =
        serde_json::json!({"type":"response.completed","response":{"output":[commentary,action]}});
    let stream = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {complete}\n\n"
    );
    let bytes = stream.as_bytes();
    initiator.write_all(bytes).await.expect("handoff action");
    let (fresh_socket, id) = reference_request(server, "Running job IDs: 1").await;
    assert_eq!(id, original);
    wait_for_terminal("automatic-reference").await;
    inspect_server(server, fresh_socket).await;
}

async fn inspect_server(server: &net::TcpListener, mut socket: net::TcpStream) {
    let status = serde_json::json!({"id":1_u64}).to_string();
    let call = serde_json::json!({"type":"function_call","name":"background_status","call_id":"server","arguments":status});
    let complete = serde_json::json!({"type":"response.completed","response":{"output":[call]}});
    let stream = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {complete}\n\n"
    );
    let bytes = stream.as_bytes();
    socket.write_all(bytes).await.expect("inspect server");
    let (reply, request, _) = capture(server).await;
    let output = request
        .pointer("/input/2/output")
        .and_then(serde_json::Value::as_str)
        .expect("server status");
    assert!(output.contains("Background job 1 running"));
    assert!(output.ends_with("server-ready"));
    respond_cached(reply, "fresh reply", 0).await;
}

async fn conversation_fixture(server: &net::TcpListener, scenario: &str) {
    let interactive = scenario == "input";
    let first = serde_json::json!({"role":"user","content":"first"});
    let reply = serde_json::json!({"role":"assistant","content":"alpha"});
    let one = serde_json::json!([first]);
    if !interactive {
        answer(server, &one, "alpha").await;
    }
    if scenario == "reload" {
        let (mut socket, _, _) = capture(server).await;
        stalled_tool(&mut socket).await;
        let (next, body, _) = capture(server).await;
        assert!(body.to_string().contains("Command timed out after 1s"));
        respond(next, "deadline verified").await;
        return;
    }
    if interactive {
        let stalled = serde_json::json!([first,reply,{"role":"user","content":"stall"}]);
        let mut socket = request(server, &stalled).await;
        socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"waiting\"}\n\n").await.expect("stall");
        let closed = socket.read(&mut [0]).await.expect("disconnect");
        assert_eq!(closed, 0);
    }
    let two = if interactive {
        serde_json::json!([first,reply,{"role":"user","content":"stall"},{"role":"assistant","content":"waiting"},{"role":"user","content":"second"}])
    } else {
        serde_json::json!([first,reply,{"role":"user","content":"second"}])
    };
    if interactive {
        let mut socket = request(server, &two).await;
        socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\ndata: {\"type\":\"response.output_item.added\",\"item\":{\"type\":\"reasoning\"}}\n\n").await.expect("reasoning");
        wait_for_terminal("release").await;
        socket.write_all(b"data: {\"type\":\"response.output_item.done\"}\n\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"beta\"}\n\ndata: {\"type\":\"response.completed\",\"response\":{\"output\":[{\"role\":\"assistant\",\"content\":\"beta\"}]}}\n\n").await.expect("reply");
    } else {
        answer(server, &two, "beta").await;
    }
    if interactive {
        let mut next = two.as_array().expect("history").clone();
        next.push(serde_json::json!({"role":"assistant","content":"beta"}));
        next.push(serde_json::json!({"role":"user","content":"third\nline"}));
        next.push(serde_json::json!({"role":"user","content":"fourth"}));
        let expected = serde_json::json!(next);
        answer(server, &expected, "delta").await;
        overridden(server, &next).await;
        chat_table(server).await;
    }
}

async fn turns(port: u16) {
    let provider = provider::preset("codex/gpt-6.3-astra:medium").expect("bundled provider");
    let client = reqwest::Client::new();
    let project = "session-history";
    let root = std::env::temp_dir().join(format!("pank-history-{port}"));
    let extensions = root.join("extensions");
    let handlers = extensions.join("tools.gleam");
    let instructions = extensions.join("instructions.gleam");
    let roles = pank::roles::Roles::new();
    let local = Some(port);
    let parent =
        pank::orchestration::parent(roles, WINDOW, &client, local, &handlers, &instructions)
            .expect("parent");
    let mut history = Conversation::default();
    for (prompt, expected) in [("first", "alpha"), ("second", "beta")] {
        let directory = root.clone();
        let name = project.to_owned();
        let draft = prompt.to_owned();
        let mut state = pank::session::new(directory, name, history).expect("session");
        let (reply, _) = pank::session::answer(&mut state, &provider, &parent, draft)
            .await
            .expect("turn");
        assert_eq!(reply, expected);
        history = pank::sessions::resume(&root, project)
            .await
            .expect("resume");
        assert_eq!(history.history, state.conversation.history);
    }
    tokio::fs::remove_dir_all(root).await.expect("cleanup");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn automatic_tool_continuation_beyond_128_requests() {
    let server = net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = server.local_addr().expect("address").port();
    let worker = std::path::Path::new(env!("CARGO_BIN_EXE_pank"));
    pank::runtime::initialize(worker);
    let provider = provider::preset("codex/gpt-6.3-astra:medium").expect("provider");
    let client = reqwest::Client::new();
    let mut history = Conversation::default();
    history
        .history
        .push(serde_json::json!({"role":"user","content":"long turn"}));
    let (sender, _receiver) = mpsc::channel(512);
    let local = Some(port);
    let send = chat::send(WINDOW, &client, local, &provider, &mut history, &sender);
    let serve = async {
        for index in 0_usize..128 {
            let (mut socket, body, _) = capture(&server).await;
            let input = body
                .get("input")
                .and_then(serde_json::Value::as_array)
                .expect("input");
            assert_eq!(input.len(), 1 + 2 * index);
            let call = serde_json::json!({"type":"function_call","name":"context_status","call_id":index.to_string(),"arguments":"{}"});
            let event =
                serde_json::json!({"type":"response.completed","response":{"output":[call]}});
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {event}\n\n"
            );
            let bytes = response.as_bytes();
            socket.write_all(bytes).await.expect("tool round");
        }
        let (last, _, _) = capture(&server).await;
        respond(last, "finished").await;
    };
    let deadline = std::time::Duration::from_secs(60);
    let run = async { tokio::join!(send, serve) };
    let (result, ()) = tokio::time::timeout(deadline, run)
        .await
        .expect("turn stalled");
    result.expect("long turn");
    assert_eq!(
        history
            .history
            .last()
            .and_then(|item| item.get("content"))
            .and_then(serde_json::Value::as_str),
        Some("finished")
    );
}

fn check_tool_details(input: &Conversation) {
    assert_eq!(
        input.history.get(4),
        Some(&serde_json::json!({"type":"function_call_output","call_id":"b","output":"live {}"}))
    );
    assert_eq!(
        input.history.get(5),
        Some(
            &serde_json::json!({"type":"function_call_output","call_id":"a","output":"Tool failed: unknown tool read"})
        )
    );
    let recorded = input.journal.records.get(&4).expect("tool outcome");
    assert_eq!(recorded.get("details"), Some(&serde_json::json!("ui-only")));
    assert_eq!(
        pank::sessions::namespaces(input).expect("entries"),
        r#"{"echo.count":[1]}"#
    );
}

async fn live_policy_sources(dir: &std::path::Path) -> std::path::PathBuf {
    let handlers = dir.join("tools.gleam");
    let tools = "import pank/document as d
import pank/tools as t
pub fn handle(event:t.Event){case event { t.Registry(_, _) -> d.Arr([]) _ -> d.Null }}";
    tokio::fs::write(&handlers, tools).await.expect("registry");
    let listeners = dir.join("listeners");
    tokio::fs::create_dir(&listeners).await.expect("listeners");
    let listener = listeners.join("echo.gleam");
    tokio::fs::write(listener,r#"import pank/listener as l
import pank/document as d
pub fn scenarios() { [l.scenario("echo", l.Invoke("1", "echo", d.Obj([]), "[]"), [])] }
pub fn register(){ l.Registered("",[l.Tool("echo","live","{\"type\":\"object\"}")]) }
pub fn update(state:String,event:l.Event,_:l.Text){case event {
l.Invoke(_,_,_,_) -> l.Updated(state,[l.Respond("live {}","ui-only","[{\"namespace\":\"echo.count\",\"data\":1}]")])
_->l.Updated(state,[])}}"#).await.expect("tool");
    let agent = dir.join("agent.gleam");
    let schedule = include_str!("../extensions/src/agent.gleam")
        .replace(
            "t.Schedule(0, _) -> d.Str(\"steer\")",
            "t.Schedule(_, 0) -> d.Str(\"last\")",
        )
        .replace(
            "t.Schedule(_, _) -> d.Str(\"first\")",
            "t.Schedule(_, _) -> d.Str(\"steer\")",
        );
    tokio::fs::write(agent, schedule).await.expect("scheduler");
    let providers = dir.join("providers");
    tokio::fs::create_dir_all(&providers)
        .await
        .expect("providers");
    let adapter = providers.join("codex.gleam");
    let source = include_str!("fixtures/provider.gleam");
    tokio::fs::write(adapter, source).await.expect("adapter");
    handlers
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_policy() {
    let server = net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = server.local_addr().expect("address").port();
    let dir = std::env::temp_dir().join(format!("live-{port}"));
    tokio::fs::create_dir(&dir).await.expect("extensions");
    let handlers = live_policy_sources(&dir).await;
    let registry = pank::jobs::Registry::default();
    let steering = steering::Steering::default();
    let binary = std::path::Path::new(env!("CARGO_BIN_EXE_pank"));
    pank::runtime::initialize(binary);
    let session = pank::handoff::session(binary);
    let changes = pank::watch::extensions(&dir).expect("watch");
    let local = Some(port);
    let (bus, _notices) = pank::host::start(&dir, &changes, local, &session);
    let host = Some(bus);
    let agent = String::from("main");
    let id = String::from("live");
    let queue = steering.clone();
    let emitter = pank::events::emitter(host, agent, id, queue);
    let start = pank::events::Event::SessionStart {
        reason: pank::events::StartReason::Startup,
    };
    pank::events::emit(&emitter, &start);
    let registry = pank::jobs::main(&registry, emitter);
    let first = "first".to_owned();
    steering::push(&steering, first);
    let turn = chat::Turn {
        refresh_min_tokens: 50_000,
        context: WINDOW,
        agent: chat::Agent::Main(None),
        origin: pank::events::TurnOrigin::User,
        registry: &registry,
        steering,
        handlers: Some(&handlers),
        progress: None,
    };
    let (updates, _receiver) = mpsc::channel(20);
    let mut input = Conversation::default();
    input
        .history
        .push(serde_json::json!({"role":"user","content":"original"}));
    let mut settings = pank::extensions::settings_in(&dir).await.expect("settings");
    pank::extensions::refresh(&mut settings).await;
    let provider = pank::extensions::active(&settings);
    let client = reqwest::Client::new();
    let send = chat::send_with_handlers(&client, local, &provider, &mut input, &updates, turn);
    let serve = async {
        let (mut socket, body, _headers) = capture(&server).await;
        assert!(
            body.get("tools")
                .and_then(serde_json::Value::as_array)
                .is_some_and(|tools| tools
                    .iter()
                    .any(
                        |tool| tool.get("name").and_then(serde_json::Value::as_str) == Some("echo")
                    ))
        );
        let calls = serde_json::json!([{"invoke":{"name":"read","arguments":"{}","call_id":"a"}},{"invoke":{"name":"echo","arguments":"{}","call_id":"b"}}]);
        let event =
            serde_json::json!({"kind":"response.completed","response":{"body":{"output":calls}}});
        let reply = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {event}\n\n"
        );
        let bytes = reply.as_bytes();
        socket.write_all(bytes).await.expect("reply");
        let (mut next, payload, _) = capture(&server).await;
        assert!(!payload.to_string().contains("ui-only"));
        assert!(payload.to_string().contains("live {}"));
        next.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {\"kind\":\"response.completed\",\"response\":{\"body\":{\"output\":[]}}}\n\n").await.expect("finish");
    };
    let fixture = async {
        serve.await;
        Ok::<(), chat::Error>(())
    };
    tokio::try_join!(send, fixture).expect("live");
    check_tool_details(&input);
    assert_eq!(
        input.history.get(3),
        Some(&serde_json::json!({"role":"user","content":"first"}))
    );
    let archive = input.history.clone();
    pank::context::select(&mut input, 1, false, 1);
    assert_eq!(
        pank::context::working(&input),
        vec![archive.get(3).expect("steer")]
    );
    pank::context::select(&mut input, 1, true, 1);
    assert_eq!(
        pank::context::working(&input),
        archive.iter().collect::<Vec<_>>()
    );
    assert_eq!(input.history, archive);
    tokio::fs::remove_dir_all(&dir).await.expect("cleanup");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tool_continuation() {
    let server = net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = server.local_addr().expect("address").port();
    let user = serde_json::json!({"role":"user","content":"read"});
    let path = std::env::temp_dir().join(format!("pank-read-{port}"));
    let contents = "Tool failed: not an error";
    tokio::fs::write(&path, contents).await.expect("fixture");
    let args = serde_json::json!({"path":path}).to_string();
    let tool =
        serde_json::json!({"type":"function_call","call_id":"c1","name":"read","arguments":args});
    let mock = async {
        let first = serde_json::json!([user]);
        let mut socket = request(&server, &first).await;
        let completed =
            serde_json::json!({"type":"response.completed","response":{"output":[tool]}});
        let data = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {completed}\n\n"
        );
        let bytes = data.as_bytes();
        socket.write_all(bytes).await.expect("write");
        let next = serde_json::json!([user,tool,{"type":"function_call_output","call_id":"c1","output":contents}]);
        answer(&server, &next, "done").await;
    };
    let worker = std::path::Path::new(env!("CARGO_BIN_EXE_pank"));
    pank::runtime::initialize(worker);
    let provider = provider::preset("codex/gpt-6.3-astra:medium").expect("bundled provider");
    let client = reqwest::Client::new();
    let mut history = Conversation {
        history: vec![user.clone()],
        ..Conversation::default()
    };
    let (sender, mut receiver) = mpsc::channel(8);
    let local = Some(port);
    let turn = chat::send(WINDOW, &client, local, &provider, &mut history, &sender);
    let ((), result) = tokio::join!(mock, turn);
    result.expect("tool");
    tokio::fs::remove_file(path).await.expect("cleanup");
    let recorded = history.journal.records.get(&2).expect("read result");
    assert_eq!(recorded.get("status"), Some(&serde_json::json!("success")));
    assert!(matches!(
        receiver.recv().await,
        Some(chat::Update::Started { .. })
    ));
    assert_eq!(
        receiver.recv().await.expect("notice"),
        chat::Update::Tool {
            call: "c1".to_owned(),
            label: "read".to_owned()
        }
    );
    assert!(matches!(
        receiver.recv().await,
        Some(chat::Update::Finished { .. })
    ));
    assert_eq!(
        receiver.recv().await.expect("start"),
        chat::Update::MessageStart
    );
    assert_eq!(
        receiver.recv().await.expect("answer"),
        chat::Update::MessageUpdate("done".to_owned())
    );
    assert_eq!(
        receiver.recv().await.expect("end"),
        chat::Update::MessageEnd
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn chat_history() {
    let worker = std::path::Path::new(env!("CARGO_BIN_EXE_pank"));
    pank::runtime::initialize(worker);
    let server = net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = server.local_addr().expect("address").port();
    tokio::join!(fixture(&server, "history"), turns(port));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn delegation_channel_errors_are_distinct() {
    let server = net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = server.local_addr().expect("address").port();
    let port = Some(address);
    let worker = std::path::Path::new(env!("CARGO_BIN_EXE_pank"));
    pank::runtime::initialize(worker);
    let provider = provider::preset("codex/gpt-6.3-astra:medium").expect("provider");
    let client = reqwest::Client::new();
    let registry = pank::jobs::Registry::default();
    for receive in [false, true] {
        let (sender, mut actions) = mpsc::channel(1);
        let roles = vec!["builder".to_owned()];
        let delegation = pank::runtime::Delegation { roles, sender };
        let steering = steering::Steering::default();
        let channel = Some(delegation);
        let turn = chat::Turn {
            agent: chat::Agent::Main(channel),
            context: WINDOW,
            refresh_min_tokens: 50_000,
            handlers: None,
            origin: pank::events::TurnOrigin::User,
            progress: None,
            registry: &registry,
            steering,
        };
        let mut history = Conversation::default();
        let (output, _updates) = mpsc::channel(8);
        let task = chat::send_with_handlers(&client, port, &provider, &mut history, &output, turn);
        let mock = async {
            if !receive {
                actions.close();
            }
            let (mut socket, _, _) = capture(&server).await;
            let call = serde_json::json!({"type":"function_call","name":"subagents_list","call_id":"probe","arguments":"{}"});
            let event =
                serde_json::json!({"type":"response.completed","response":{"output":[call]}});
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {event}\n\n"
            );
            let bytes = response.as_bytes();
            socket.write_all(bytes).await.expect("delegate");
            if receive {
                let request = actions.recv().await.expect("request");
                drop(request);
            }
        };
        let (result, ()) = tokio::join!(task, mock);
        if receive {
            assert!(matches!(result, Err(chat::Error::DelegationReply(_))));
        } else {
            assert!(matches!(result, Err(chat::Error::Delegation(_))));
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn worker_recovery() {
    run_recovery(recovery::Case::Workers, "worker_recovery").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn job_recovery() {
    run_recovery(recovery::Case::Jobs, "job_recovery").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn job_retirement_preserves_completed_worker_reply() {
    run_recovery(
        recovery::Case::JobsRetirement,
        "job_retirement_preserves_completed_worker_reply",
    )
    .await;
}

async fn run_recovery(case: recovery::Case, name: &str) {
    if std::env::var_os("PANK_TEST_HOME").is_some() {
        let server = net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = server.local_addr().expect("address").port();
        let provider = async {
            match case {
                recovery::Case::Workers => {
                    workers(&server).await;
                    cancellation_probe(&server).await;
                }
                recovery::Case::Jobs | recovery::Case::JobsRetirement => {
                    background_request(&server).await;
                    interrupted_history(&server).await;
                }
            }
        };
        let scenario = async {
            tokio::join!(provider, Box::pin(recovery::run(port, case)));
        };
        let limit = recovery::WORKFLOW_TIMEOUT;
        tokio::time::timeout(limit, scenario)
            .await
            .expect("workflow");
        return;
    }
    let root = std::env::temp_dir().join(format!("pank-{name}-{}", std::process::id()));
    tokio::fs::create_dir(&root).await.expect("fixture");
    let project = root.join("workspace");
    tokio::fs::create_dir(&project).await.expect("workspace");
    worker_plan(&project).await;
    let binary = std::env::current_exe().expect("binary");
    let status = process::Command::new(binary)
        .args(["--exact", name, "--nocapture"])
        .current_dir(&project)
        .env("HOME", &root)
        .env("PANK_TEST_HOME", &root)
        .env_remove("PANK_CONFIG_DIR")
        .env_remove("PANK_EXTENSIONS_DIR")
        .env_remove("CODEX_HOME")
        .env("HC_TERMINAL_ID", "fixture")
        .kill_on_drop(true)
        .output()
        .await
        .expect("child");
    tokio::fs::remove_dir_all(root).await.expect("cleanup");
    let stderr = String::from_utf8_lossy(&status.stderr);
    let stdout = String::from_utf8_lossy(&status.stdout);
    assert!(status.status.success(), "{stdout}\n{stderr}");
}

async fn verify_pending(port: u16) {
    let home = std::env::var_os("PANK_TEST_HOME").expect("fixture home");
    let home = std::path::PathBuf::from(home);
    let root = home.join(".config/pank/sessions");
    let project = format!("fixture-{port}");
    let saved = pank::sessions::resume(&root, &project)
        .await
        .expect("resume");
    let history = serde_json::json!(saved.history).to_string();
    assert!(!history.contains("result-b"));
    assert_eq!(history.matches("notice steering").count(), 1);
    let [notice]: [String; 1] = saved
        .pending_notices
        .try_into()
        .expect("one pending notice");
    assert!(notice.contains("result-b"));
}

async fn interactive(child: &mut process::Command, mode: &str, port: u16) {
    assert!(child.status().await.expect("exit").success());
    if matches!(mode, "cache" | "context" | "handoff" | "models") {
        child.arg("--continue");
        assert!(child.status().await.expect("restart").success());
    }
    if mode == "reference" {
        reference::restarts(child, port).await;
    }
    if mode == "resume" {
        resume::restarts(child, port).await;
    }
    if mode == "models" {
        assert!(child.status().await.expect("local restart").success());
    }
    if mode == "notice" {
        verify_pending(port).await;
        let home = std::env::var_os("PANK_TEST_HOME").expect("fixture");
        let invalid = std::path::PathBuf::from(home).join("settings.gleam");
        tokio::fs::write(invalid, include_str!("../extensions/src/config.gleam"))
            .await
            .expect("restore config");
        assert!(child.status().await.expect("restart").success());
    }
}

async fn search(server: &net::TcpListener, child: &mut process::Command, port: u16) {
    let listener = net::TcpListener::bind("127.0.0.1:0").await.expect("exa");
    let address = listener.local_addr().expect("exa address");
    child.env("EXA_SERVER", format!("http://{address}"));
    child.env("EXA_API_KEY", exa::KEY);
    let sessions = async {
        interactive(child, "exa", port).await;
        child.env_remove("EXA_API_KEY");
        interactive(child, "exa", port).await;
    };
    tokio::select! {
        never = exa::server(&listener) => never,
        () = exa::fixture(server) => {}
        () = sessions => {}
    }
}

async fn connect(server: &net::TcpListener, child: &mut process::Command, port: u16) {
    let listener = net::TcpListener::bind("127.0.0.1:0").await.expect("mcp");
    let address = listener.local_addr().expect("mcp address");

    let home = std::env::var_os("PANK_TEST_HOME").expect("fixture home");
    let path = std::path::PathBuf::from(home).join("mcp-address");
    tokio::fs::write(path, format!("http://{address}/mcp"))
        .await
        .expect("MCP endpoint");
    child.env("MCP_REMOTE_KEY", mcp::KEY);
    tokio::select! {
        never = mcp::server(&listener) => never,
        () = mcp::fixture(server) => {}
        () = interactive(child, "mcp", port) => {}
    }
}

async fn monitor(server: &net::TcpListener, child: &mut process::Command, port: u16) {
    let listener = net::TcpListener::bind("127.0.0.1:0").await.expect("ci");
    let address = listener.local_addr().expect("ci address");
    child
        .env("WOODPECKER_SERVER", format!("http://{address}/"))
        .env("WOODPECKER_TOKEN", woodpecker::TOKEN);
    tokio::select! {
        never = woodpecker::server(&listener) => never,
        () = woodpecker::fixture(server) => {}
        () = interactive(child, "woodpecker", port) => {}
    }
}

async fn ui_previews(server: &net::TcpListener, child: &mut process::Command, port: u16) {
    let session = interactive(child, "ui", port);
    tokio::pin!(session);
    let mut id = 1_usize;
    loop {
        tokio::select! {
            () = &mut session => return,
            () = preview_turn(server, id) => {
                id = id.checked_add(1).expect("preview call id");
            }
        }
    }
}

async fn play(server: &net::TcpListener, child: &mut process::Command, mode: &str, port: u16) {
    if mode == "ui" {
        return ui_previews(server, child, port).await;
    }
    if mode == "provider" {
        interactive(child, mode, port).await;
        return;
    }
    if mode == "woodpecker" {
        monitor(server, child, port).await;
        return;
    }
    if mode == "exa" {
        search(server, child, port).await;
        return;
    }
    if mode == "mcp" {
        connect(server, child, port).await;
        return;
    }
    if mode == "account" {
        tokio::select! {
            never = accounts::fixture(server) => never,
            () = interactive(child, mode, port) => {}
        }
        return;
    }
    if mode == "models" {
        tokio::select! {
            never = discovery::fixture(server) => never,
            () = interactive(child, mode, port) => {}
        }
        return;
    }
    if mode == "messenger" {
        tokio::select! {
            () = messenger::fixture(server) => {}
            () = interactive(child, mode, port) => {}
        }
        return;
    }
    tokio::join!(fixture(server, mode), interactive(child, mode, port));
}

fn provide(child: &mut process::Command, port: u16) {
    let scenario = std::env::var_os("PANK_SCENARIO");
    let value = port.to_string();
    child.args(["--local-port", &value]);
    if matches!(
        scenario.as_deref().and_then(std::ffi::OsStr::to_str),
        Some("account" | "models")
    ) {
        let home = std::env::var_os("PANK_TEST_HOME").expect("fixture home");
        let root = std::path::PathBuf::from(home);
        accounts::prepare(&root);
    }
}

fn configure_presets() {
    let home = std::env::var_os("PANK_TEST_HOME").expect("fixture home");
    let config = std::path::PathBuf::from(home).join("settings.gleam");
    let source = include_str!("../extensions/src/config.gleam").replace(
            "c.defaults()",
            "c.Settings(..c.defaults(), models: [c.preset(\"codex/gpt-6.1-sol:medium\"), c.preset(\"codex/gpt-6.3-astra:medium\"), c.preset(\"codex/gpt-6.1-terra:high\")])",
        );
    std::fs::write(config, source).expect("preset configuration");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn terminal_chat() {
    use std::io::IsTerminal as _;
    let server = net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = server.local_addr().expect("address").port();
    let binary = match std::env::var_os("PANK_TEST_BINARY") {
        Some(path) => path,
        None => env!("CARGO_BIN_EXE_pank").into(),
    };
    let absolute = std::path::absolute(binary).expect("absolute path");
    pank::runtime::initialize(&absolute);
    let mut child = process::Command::new(absolute);
    child
        .env_remove("EXA_API_KEY")
        .env_remove("PANK_CONFIG_DIR")
        .env_remove("PANK_EXTENSIONS_DIR");
    if let Some(home) = std::env::var_os("PANK_TEST_HOME") {
        let extensions = std::path::PathBuf::from(&home).join("extensions");
        let project = std::path::PathBuf::from(&home).join("fixture");
        let scenario = std::env::var_os("PANK_SCENARIO");
        if matches!(
            scenario.as_deref().and_then(std::ffi::OsStr::to_str),
            Some("tools" | "mcp" | "exa" | "handoff" | "subagents" | "delegation")
        ) {
            worker_plan(&project).await;
        }
        let settings = std::path::PathBuf::from(&home).join("settings.gleam");
        std::fs::copy("extensions/src/config.gleam", &settings).expect("initial settings");
        child
            .current_dir(project)
            .env("PANK_EXTENSIONS_DIR", "missing-extensions")
            .arg("--config")
            .arg(settings)
            .env_remove("CODEX_HOME")
            .env("HOME", home)
            .arg("--extensions-dir")
            .arg(extensions);
    }
    child.kill_on_drop(true);
    provide(&mut child, port);
    if std::io::stdin().is_terminal() && std::env::args().any(|arg| arg == "--nocapture") {
        let mode = std::env::var_os("PANK_SCENARIO")
            .expect("scenario")
            .into_string()
            .expect("name");
        if mode == "handoff" {
            child.arg("--no-mcp");
        }
        if mode == "presets" {
            configure_presets();
        }
        if matches!(
            mode.as_str(),
            "input" | "delegation" | "notice" | "performance" | "tools"
        ) {
            let home = std::env::var_os("PANK_TEST_HOME").expect("fixture");
            let root = std::path::PathBuf::from(home).join(".config/pank/sessions");
            let project = format!("fixture-{port}");
            let mut saved = Conversation {
                history: vec![
                    serde_json::json!({"role":"user","content":"first"}),
                    serde_json::json!({"role":"assistant","content":"alpha"}),
                ],
                ..Conversation::default()
            };
            if mode == "tools" {
                progress::seed(&mut saved);
            }
            if mode == "performance" {
                let turns: usize = 500;
                for index in 0..turns {
                    saved.history.push(
                        serde_json::json!({"role":"user","content":format!("question-{index}")}),
                    );
                    saved.history.push(
                        serde_json::json!({"role":"assistant","content":format!("answer-{index}")}),
                    );
                }
            }
            if mode == "notice" {
                let notice = "Subagent 2 (reviewer): result-b".to_owned();
                saved.pending_notices.push(notice);
            }
            pank::sessions::save(&root, &project, "1", &saved)
                .await
                .expect("checkpoint");
            child.arg("--continue");
        }
        let scenario = play(&server, &mut child, &mode, port);
        let deadline = std::time::Duration::from_secs(300);
        tokio::time::timeout(deadline, scenario)
            .await
            .expect("terminal scenario");
    } else {
        let closed = std::process::Stdio::null();
        let output = child.stdin(closed).output().await.expect("empty input");
        assert!(output.status.success());
        assert_eq!(output.stdout, b"");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn caching_preserves_prefix_and_distinguishes_unreported_reads() {
    let server = net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = server.local_addr().expect("address").port();
    let worker = std::path::Path::new(env!("CARGO_BIN_EXE_pank"));
    pank::runtime::initialize(worker);
    let provider = provider::preset("codex/gpt-6.3-astra:low").expect("preset");
    let key = "fixture-session".to_owned();
    let mut conversation = Conversation {
        cache_key: Some(key),
        ..Conversation::default()
    };
    let client = reqwest::Client::new();
    let mut prefix = None;
    for (details, expected) in [
        (
            serde_json::json!({"cache_write_tokens":2048_u32}),
            "cached --, written 2048",
        ),
        (
            serde_json::json!({"cached_tokens":0_u32}),
            "cached 0, written --, prefix unchanged",
        ),
        (
            serde_json::json!({"cached_tokens":2048_u32}),
            "cached 2048, written --",
        ),
    ] {
        let (sender, _receiver) = mpsc::channel(8);
        let user = serde_json::json!({"role":"user","content":expected});
        conversation.history.push(user);
        let mock = async {
            let (mut socket, data, headers) = capture(&server).await;
            assert!(headers.contains("session-id: fixture-session"));
            assert!(headers.contains("thread-id: fixture-session"));
            assert_eq!(
                data.get("prompt_cache_key"),
                Some(&serde_json::json!("fixture-session"))
            );
            assert_eq!(data.get("model"), Some(&serde_json::json!("gpt-6.3-astra")));
            assert_eq!(
                data.pointer("/reasoning/effort"),
                Some(&serde_json::json!("low"))
            );
            let instructions = data.get("instructions").expect("instructions");
            assert_eq!(
                prefix.get_or_insert_with(|| instructions.clone()),
                instructions
            );
            let completed = serde_json::json!({"type":"response.completed","response":{"usage":{"input_tokens":4096_u32,"input_tokens_details":details},"output":[{"role":"assistant","content":"answer"}]}});
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {completed}\n\n"
            );
            let bytes = response.as_bytes();
            socket.write_all(bytes).await.expect("reply");
            Ok::<(), chat::Error>(())
        };
        let local = Some(port);
        let turn = chat::send(
            WINDOW,
            &client,
            local,
            &provider,
            &mut conversation,
            &sender,
        );
        let ((), metrics) = tokio::try_join!(mock, turn).expect("request");
        assert_eq!(
            chat::cache_report(&metrics.cache, 0, None).await,
            format!("Request 1: input 4096, {expected}")
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn malformed_quota_reset_preserves_reply_and_usage() {
    let server = net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = server.local_addr().expect("address").port();
    let mock = async {
        let (mut socket, _, _) = capture(&server).await;
        let response = concat!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n",
            "x-codex-secondary-window-minutes: 300\r\n",
            "x-codex-secondary-used-percent: 25\r\n",
            "x-codex-secondary-reset-at: unknown\r\n\r\n",
            "data: {\"type\":\"response.output_text.delta\",\"delta\":\"hello\"}\n\n",
            "data: {\"type\":\"response.completed\",\"response\":{\"output\":[]}}\n\n"
        );
        let bytes = response.as_bytes();
        socket.write_all(bytes).await.expect("reply");
    };
    let client = reqwest::Client::new();
    let worker = std::path::Path::new(env!("CARGO_BIN_EXE_pank"));
    pank::runtime::initialize(worker);
    let provider = provider::preset("codex/gpt-6.3-astra:medium").expect("bundled provider");
    let mut conversation = Conversation::default();
    let (sender, mut receiver) = mpsc::channel(8);
    let local = Some(port);
    let turn = chat::send(
        WINDOW,
        &client,
        local,
        &provider,
        &mut conversation,
        &sender,
    );
    let ((), result) = tokio::join!(mock, turn);
    let window = result.expect("reply").five_hour.expect("quota");
    assert_eq!(window.reset_at, None);
    assert_eq!(window.used_percent.to_string(), "25");
    assert!(matches!(
        receiver.try_recv(),
        Ok(chat::Update::MessageStart)
    ));
    assert!(
        matches!(receiver.try_recv(), Ok(chat::Update::MessageUpdate(text)) if text == "hello")
    );
    assert!(matches!(receiver.try_recv(), Ok(chat::Update::MessageEnd)));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn usage_tool_reads_the_calling_request_without_mutating_the_prefix() {
    let server = net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = server.local_addr().expect("address").port();
    let user = serde_json::json!({"role":"user","content":"report usage"});
    let mut conversation = Conversation {
        history: vec![user.clone()],
        ..Conversation::default()
    };
    let mock = async {
        let (mut socket, first, _) = capture(&server).await;
        let call = serde_json::json!({"type":"function_call","name":"context_status","call_id":"status","arguments":"{}"});
        let result = serde_json::json!({"type":"response.completed","response":{"output":[call],"usage":{"input_tokens":230_000_u32,"input_tokens_details":{"cached_tokens":210_000_u32,"cache_write_tokens":1000_u32}}}});
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {result}\n\n"
        );
        let bytes = response.as_bytes();
        socket.write_all(bytes).await.expect("reply");
        let (mut final_socket, next, _) = capture(&server).await;
        assert_eq!(next.get("instructions"), first.get("instructions"));
        let report = "Context: 1 of 1 turns active. Omitted: []\nLast request: 42000 input tokens left against Pank's 272000 budget.\nAutomatic refresh at 272000 input tokens. context_refresh is available only above 50000 input tokens.\nRequest 1: input 230000, cached 210000, written 1000";
        let expected = serde_json::json!([user,call,{"type":"function_call_output","call_id":"status","output":report}]);
        assert_eq!(next.get("input"), Some(&expected));
        final_socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {\"type\":\"response.completed\",\"response\":{\"output\":[]}}\n\n").await.expect("finish");
        Ok::<(), chat::Error>(())
    };
    let client = reqwest::Client::new();
    let worker = std::path::Path::new(env!("CARGO_BIN_EXE_pank"));
    pank::runtime::initialize(worker);
    let provider = provider::preset("codex/gpt-6.3-astra:medium").expect("bundled provider");
    let (sender, _receiver) = mpsc::channel(8);
    let local = Some(port);
    let turn = chat::send(
        WINDOW,
        &client,
        local,
        &provider,
        &mut conversation,
        &sender,
    );
    let ((), metrics) = tokio::try_join!(mock, turn).expect("metrics");
    assert_eq!(metrics.cache.len(), 2);
    assert!(conversation.omitted.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stop_reminder_only_reaches_next_request_above_target() {
    let server = net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = server.local_addr().expect("address").port();
    let client = reqwest::Client::new();
    let worker = std::path::Path::new(env!("CARGO_BIN_EXE_pank"));
    pank::runtime::initialize(worker);
    let provider = provider::preset("codex/gpt-6.3-astra:medium").expect("bundled provider");
    let (sender, _receiver) = mpsc::channel(8);
    let mut conversation = Conversation::default();
    for (count, remind) in [(220_000_u32, false), (200_000, true), (150_000, false)] {
        let user = serde_json::json!({"role":"user","content":"next"});
        conversation.history.push(user);
        let archive = conversation.history.clone();
        let mock = async {
            let (mut socket, data, _) = capture(&server).await;
            let input = data
                .get("input")
                .and_then(serde_json::Value::as_array)
                .expect("input");
            let note = input.iter().find(|item| {
                item.get("role").and_then(serde_json::Value::as_str) == Some("developer")
            });
            assert_eq!(note.is_some(), remind);
            if let Some(value) = note {
                let content = value
                    .get("content")
                    .and_then(serde_json::Value::as_str)
                    .expect("content");
                assert!(content.contains("220000"));
                assert!(!content.contains("select_turn"));
            }
            let result = serde_json::json!({"type":"response.completed","response":{"output":[],"usage":{"input_tokens":count}}});
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {result}\n\n"
            );
            let bytes = response.as_bytes();
            socket.write_all(bytes).await.expect("reply");
        };
        let local = Some(port);
        let turn = chat::send(
            WINDOW,
            &client,
            local,
            &provider,
            &mut conversation,
            &sender,
        );
        let ((), result) = tokio::join!(mock, turn);
        result.expect("request");
        assert_eq!(conversation.history, archive);
    }
}

async fn replay_fixture(fixture: &serde_json::Value) -> chat::Metrics {
    let server = net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = server.local_addr().expect("address").port();
    let mock = async {
        let (mut socket, _, _) = capture(&server).await;
        let mut response = String::from(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n",
        );
        let headers = fixture
            .get("headers")
            .and_then(serde_json::Value::as_object)
            .expect("headers");
        for (name, value) in headers {
            let text = value.as_str().expect("header string");
            let line = format!("{name}: {text}\r\n");
            response.push_str(&line);
        }
        response.push_str("\r\n");
        if let Some(limits) = fixture.get("rate_limits") {
            let event = serde_json::json!({"type":"codex.rate_limits","rate_limits":limits});
            let frame = format!("data: {event}\n\n");
            response.push_str(&frame);
        }
        let message = serde_json::json!({"role":"assistant","content":"sentinel-body"});
        let delta =
            serde_json::json!({"type":"response.output_text.delta","delta":"sentinel-body"});
        let usage = fixture.get("usage");
        let completed = serde_json::json!({"type":"response.completed","response":{"id":"sentinel-id","output":[message],"usage":usage}});
        let frames = format!("data: {delta}\n\ndata: {completed}\n\n");
        response.push_str(&frames);
        let bytes = response.as_bytes();
        socket.write_all(bytes).await.expect("fixture");
    };
    let client = reqwest::Client::new();
    let worker = std::path::Path::new(env!("CARGO_BIN_EXE_pank"));
    pank::runtime::initialize(worker);
    let provider = provider::preset("codex/gpt-6.3-astra:medium").expect("provider");
    let mut conversation = Conversation::default();
    let (sender, mut receiver) = mpsc::channel(8);
    let local = Some(port);
    let turn = chat::send(
        WINDOW,
        &client,
        local,
        &provider,
        &mut conversation,
        &sender,
    );
    let ((), result) = tokio::join!(mock, turn);
    let metrics = result.expect("valid reply survives optional metadata");
    assert!(matches!(
        receiver.try_recv(),
        Ok(chat::Update::MessageStart)
    ));
    assert!(
        matches!(receiver.try_recv(), Ok(chat::Update::MessageUpdate(text)) if text == "sentinel-body")
    );
    assert!(matches!(receiver.try_recv(), Ok(chat::Update::MessageEnd)));
    assert_eq!(conversation.history.len(), 1);
    metrics
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn replay_provider_corpus() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/provider");
    let mut count = 0_usize;
    for entry in std::fs::read_dir(root).expect("corpus") {
        let path = entry.expect("fixture").path();
        if path.extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        let bytes = std::fs::read(&path).expect("fixture bytes");
        let value = serde_json::from_slice(&bytes).expect("fixture json");
        let metrics = replay_fixture(&value).await;
        match path.file_stem().and_then(std::ffi::OsStr::to_str) {
            Some("codex-empty-reset") => {
                let weekly = metrics.weekly.expect("weekly quota");
                assert_eq!(weekly.reset_at, Some(1_797_667_535));
                assert_eq!(weekly.used_percent.to_string(), "6");
                assert!(metrics.five_hour.is_none());
                let usage = metrics.usage.expect("usage");
                assert_eq!(pank::requests::input(&usage), Some(2438));
            }
            Some("observed-usage") => {
                let usage = metrics.usage.expect("usage");
                assert_eq!(pank::requests::input(&usage), Some(181_333));
                assert_eq!(pank::requests::cached(&usage), Some(177_152));
            }
            Some("malformed") => {
                assert!(metrics.usage.is_none());
                assert_eq!(metrics.five_hour.expect("quota").reset_at, None);
                assert_eq!(metrics.weekly.expect("weekly").minutes, 10_080);
            }
            _ => assert_eq!(metrics.cache.len(), 1),
        }
        count += 1;
    }
    assert!(count >= 3);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn capture_only_allowed_metadata() {
    let path = std::env::temp_dir().join(format!("pank-response-{}.json", std::process::id()));
    if std::env::var_os("PANK_CAPTURE_TEST").is_some() {
        let fixture = serde_json::json!({"headers":{"x-private":"sentinel-header","x-codex-primary-reset-at":"sentinel-reset"},"usage":{"input_tokens":42_u32,"secret":"sentinel-usage","input_tokens_details":{"cached_tokens":"sentinel-text"}},"rate_limits":{"primary":{"window_minutes":300_u32,"extra":"sentinel-limit"}}});
        let metrics = replay_fixture(&fixture).await;
        assert!(metrics.usage.is_none());
        return;
    }
    let binary = std::env::current_exe().expect("binary");
    let result = process::Command::new(binary)
        .args(["--exact", "capture_only_allowed_metadata"])
        .env("PANK_CAPTURE_TEST", "1")
        .env("PANK_CAPTURE_RESPONSE", &path)
        .status()
        .await
        .expect("recorder");
    assert!(result.success());
    let content = std::fs::read_to_string(&path).expect("capture");
    std::fs::remove_file(path).expect("clean capture");
    assert!(!content.contains("sentinel"));
    let fixture: serde_json::Value = serde_json::from_str(&content).expect("json");
    assert_eq!(
        fixture
            .get("usage")
            .and_then(|usage| usage.get("input_tokens"))
            .and_then(serde_json::Value::as_u64),
        Some(42)
    );
    let metrics = replay_fixture(&fixture).await;
    assert!(metrics.usage.is_none());
}

fn write_sources(home: &std::path::Path) {
    for (name, prompt, model) in [
        ("settings/config.gleam", "environment", "gpt-6.2-astra"),
        ("custom.gleam", "explicit", "gpt-6.2-sol"),
    ] {
        let source = format!(
            r#"import pank/config as c
pub fn settings() {{ c.Settings(..c.defaults(), system_prompt: "{prompt}", load_agents_md: c.NoAgentsMd, models: [c.preset("codex/{model}:low")]) }}"#
        );
        let file = home.join(name);
        std::fs::write(file, source).expect("config");
    }
    let directory = home.join("theme.gleam");
    std::fs::create_dir_all(directory).expect("directory");
    let agent = home.join("custom-agent.gleam");
    let override_source =
        include_str!("../extensions/src/agent.gleam").replace("<> prompt,", r#"<> "overridden","#);
    std::fs::write(agent, override_source).expect("agent");
    let original = home.join("original-agent.gleam");
    let bundled = pank::modules::source(pank::modules::Extension::Agent);
    std::fs::write(original, bundled).expect("original");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cli_sources() {
    let server = net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = server.local_addr().expect("address").port().to_string();
    let home = std::env::temp_dir().join(format!("pank-sources-{port}"));
    let settings = home.join("settings");
    let extensions = home.join("extensions");
    std::fs::create_dir_all(&settings).expect("settings");
    std::fs::create_dir_all(&extensions).expect("extensions");
    write_sources(&home);
    let command = || {
        let mut child = process::Command::new(env!("CARGO_BIN_EXE_pank"));
        child
            .current_dir(&home)
            .env("HOME", &home)
            .env("PANK_CONFIG_DIR", &settings)
            .env("PANK_EXTENSIONS_DIR", &extensions)
            .args(["--local-port", &port, "-p", "probe"])
            .kill_on_drop(true);
        child
    };
    let run = async {
        for name in ["missing-theme.gleam", "theme.gleam"] {
            let missing = command()
                .args(["-e", name])
                .output()
                .await
                .expect("invalid path");
            assert!(!missing.status.success());
            assert!(String::from_utf8_lossy(&missing.stderr).contains(name));
        }
        for flags in [
            vec![],
            vec!["--config", "custom.gleam", "--extensions-dir", "settings"],
            vec!["-e", "custom-agent.gleam", "-e", "original-agent.gleam"],
            vec!["--no-extensions"],
            vec!["--no-extensions", "-e", "custom-agent.gleam"],
        ] {
            let output = command().args(flags).output().await.expect("run");
            assert!(output.status.success(), "{:?}", output.stderr);
        }
    };
    let mock = async {
        for (prompt, model) in [
            ("environment", "gpt-6.2-astra"),
            ("explicit", "gpt-6.2-sol"),
            ("environment", "gpt-6.2-astra"),
            ("environment", "gpt-6.2-astra"),
            ("overridden", "gpt-6.2-astra"),
        ] {
            let (socket, body, _) = capture(&server).await;
            assert_eq!(body.get("model").expect("model"), model);
            let text = body
                .get("instructions")
                .and_then(serde_json::Value::as_str)
                .expect("instructions");
            assert!(text.ends_with(prompt));
            respond(socket, "ok").await;
        }
    };
    let deadline = std::time::Duration::from_secs(60);
    tokio::time::timeout(deadline, async { tokio::join!(run, mock) })
        .await
        .expect("sources");
    std::fs::remove_dir_all(home).expect("cleanup");
}

async fn headless_replies(server: &net::TcpListener) {
    let wait = std::time::Duration::from_secs(20);
    let user = serde_json::json!({"role":"user","content":"first"});
    let first = serde_json::json!([user]);
    let pending = request(server, &first);
    let mut socket = tokio::time::timeout(wait, pending)
        .await
        .expect("first request");
    let call = serde_json::json!({"type":"function_call","call_id":"check","name":"read","arguments":"{\"path\":\"probe\"}"});
    let response = serde_json::json!({"type":"response.completed","response":{"output":[call]}});
    let wire = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {response}\n\n"
    );
    let bytes = wire.as_bytes();
    socket.write_all(bytes).await.expect("tool");
    drop(socket);
    let result =
        serde_json::json!({"type":"function_call_output","call_id":"check","output":"hidden"});
    let continuation = serde_json::json!([user, call, result]);
    let followup = request(server, &continuation);
    let mut reply = tokio::time::timeout(wait, followup)
        .await
        .expect("continuation request");
    let mut stream = String::from(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
    );
    let text = "abcd".repeat(16);
    for delta in text.chars() {
        let event = serde_json::json!({"type":"response.output_text.delta","delta":delta});
        let frame = format!("data: {event}\n\n");
        stream.push_str(&frame);
    }
    let assistant = serde_json::json!({"role":"assistant","content":text});
    let completed =
        serde_json::json!({"type":"response.completed","response":{"output":[assistant]}});
    let frames = format!("{stream}data: {completed}\n\n");
    let payload = frames.as_bytes();
    reply.write_all(payload).await.expect("streaming reply");
    drop(reply);
    let second =
        serde_json::json!([user,call,result,assistant,{"role":"user","content":"second\nline\n"}]);
    answer(server, &second, "beta").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn headless_chat() {
    let server = net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = server.local_addr().expect("address").port().to_string();
    let home = std::env::temp_dir().join(format!("pank-print-{port}"));
    std::fs::create_dir_all(&home).expect("home");
    let binary = std::fs::canonicalize(env!("CARGO_BIN_EXE_pank")).expect("binary");
    let command = || {
        let mut cmd = process::Command::new(&binary);
        cmd.current_dir(&home)
            .env("HOME", &home)
            .env_remove("PANK_CONFIG_DIR")
            .env_remove("PANK_EXTENSIONS_DIR")
            .env_remove("CODEX_HOME")
            .args(["--local-port", &port])
            .kill_on_drop(true);
        cmd
    };
    let mock = headless_replies(&server);
    let run = async {
        let empty = command()
            .args(["-p", " "])
            .output()
            .await
            .expect("empty prompt");
        assert!(!empty.status.success());
        assert_eq!(empty.stdout, b"");
        assert!(String::from_utf8_lossy(&empty.stderr).contains("Provide a prompt"));
        let probe = home.join("probe");
        std::fs::write(probe, "hidden").expect("fixture");
        let mut print = command();
        print.args(["-p", "first"]);
        let pending = print.output();
        let limit = std::time::Duration::from_secs(30);
        let first = tokio::time::timeout(limit, pending)
            .await
            .expect("first print deadline")
            .expect("print");
        assert!(first.status.success(), "{:?}", first.stderr);
        let expected = "abcd".repeat(16);
        assert_eq!(first.stdout, format!("{expected}\n").as_bytes());
        let input_path = home.join("stdin");
        std::fs::write(&input_path, b"second\nline\n").expect("write");
        let input = std::fs::File::open(input_path).expect("open");
        let second = command()
            .args(["-c", "--json"])
            .stdin(input)
            .output()
            .await
            .expect("resume");
        assert!(second.status.success(), "{:?}", second.stderr);
        let result: serde_json::Value = serde_json::from_slice(&second.stdout).expect("JSON");
        assert_eq!(result.get("request_count"), Some(&serde_json::json!(1_u32)));
        assert_eq!(result.get("text"), Some(&serde_json::json!("beta")));
        assert!(result.get("paused").is_none());
    };
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(60);
    tokio::pin!(run);
    let serve = async {
        tokio::select! {
            () = mock => {}
            () = &mut run => panic!("headless chat exited before the resumed reply"),
        }
    };
    tokio::time::timeout_at(deadline, serve)
        .await
        .expect("headless requests through the resumed reply");
    let finish = async {
        tokio::select! {
            () = run => {}
            _ = capture(&server) => panic!("unexpected provider request after the resumed reply"),
        }
    };
    tokio::time::timeout_at(deadline, finish)
        .await
        .expect("headless exit after the resumed reply");
    std::fs::remove_dir_all(&home).expect("cleanup");
}
