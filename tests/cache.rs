use futures_util::future::BoxFuture;
use pank::{
    chat,
    context::{self, Conversation},
    provider,
    requests::{Change, Record},
    sessions,
};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use tokio::{
    fs,
    io::{self, AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _},
    net, process,
    sync::mpsc,
};

const PROJECT: &str = "fixture";
const SENTINEL: &str = "sentinel-private";
const TOOLS: usize = 40;

async fn listen() -> (net::TcpListener, u16) {
    let server = net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = server.local_addr().expect("address").port();
    (server, port)
}

async fn directory(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("pank-{name}-{}", std::process::id()));
    fs::create_dir(&root).await.expect("fixture");
    root
}

async fn capture(server: &net::TcpListener) -> (net::TcpStream, String) {
    let (socket, _) = server.accept().await.expect("accept");
    let mut reader = io::BufReader::new(socket);
    let mut headers = String::new();
    while !headers.ends_with("\r\n\r\n") {
        let size = reader.read_line(&mut headers).await.expect("headers");
        assert_ne!(size, 0);
    }
    let length = headers
        .lines()
        .find_map(|line| line.strip_prefix("content-length: "))
        .expect("length")
        .parse::<usize>()
        .expect("bytes");
    let mut body = vec![0; length];
    reader.read_exact(&mut body).await.expect("body");
    let text = String::from_utf8(body).expect("text");
    (reader.into_inner(), text)
}

async fn reply(mut socket: net::TcpStream, output: &Value, usage: &Value) {
    let event = json!({"type":"response.completed","response":{"output":output,"usage":usage}});
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {event}\n\n"
    );
    let bytes = response.as_bytes();
    socket.write_all(bytes).await.expect("reply");
}

async fn answer(server: &net::TcpListener, cached: Option<u32>) -> String {
    let (socket, body) = capture(server).await;
    let score: f64 = 2.638_344_616_030_823e-256;
    let output = json!([
        {"type":"reasoning","encrypted_content":"opaque","score":score},
        {"role":"assistant","content":"answer"}
    ]);
    let input: u32 = 4096;
    let usage = json!({"input_tokens":input,"input_tokens_details":{"cached_tokens":cached}});
    reply(socket, &output, &usage).await;
    body
}

async fn call_tools(server: &net::TcpListener) {
    let (socket, _) = capture(server).await;
    let calls = (0..TOOLS)
        .map(|index| {
            let arguments = r#"{"path":"large.txt"}"#;
            json!({"type":"function_call","name":"read","call_id":format!("call-{index}"),"arguments":arguments})
        })
        .collect();
    reply(socket, &calls, &Value::Null).await;
}

fn parse(body: &str) -> Value {
    serde_json::from_str(body).expect("json")
}

fn assert_extends(previous: &str, next: &str) {
    let before = parse(previous);
    let after = parse(next);
    for field in [
        "instructions",
        "model",
        "prompt_cache_key",
        "reasoning",
        "tools",
    ] {
        assert!(before.get(field).is_some(), "{field}");
        assert_eq!(before.get(field), after.get(field), "{field}");
    }
    let prefix = before.get("input").expect("input").to_string();
    let history = after.get("input").expect("input").to_string();
    let shared = prefix.strip_suffix(']').expect("array");
    assert!(history.starts_with(shared));
    assert!(history.len() > prefix.len());
}

fn command(home: &Path, port: u16, prompt: &str) -> process::Command {
    let binary = env!("CARGO_BIN_EXE_pank");
    let number = port.to_string();
    let extensions = home.join("extensions");
    let workspace = home.join("work");
    let mut child = process::Command::new(binary);
    child
        .args(["--local-port", &number])
        .args(["--continue", "-p", prompt, "--extensions-dir"])
        .arg(extensions)
        .current_dir(workspace)
        .env("HOME", home)
        .env_remove("CODEX_HOME")
        .env_remove("PANK_CONFIG_DIR")
        .env_remove("PANK_EXTENSIONS_DIR")
        .kill_on_drop(true);
    child
}

async fn restart(
    home: &Path,
    port: u16,
    prompt: &str,
    server: impl Future<Output = String>,
) -> String {
    let mut child = command(home, port, prompt);
    let (output, body) = tokio::join!(child.output(), server);
    let finished = output.expect("process");
    let errors = String::from_utf8_lossy(&finished.stderr);
    assert!(finished.status.success(), "{errors}");
    body
}

async fn requests(home: &Path, port: u16) -> Vec<Record> {
    let root = home.join(".config/pank/sessions");
    let project = format!("fixture-{port}");
    let saved = sessions::resume(&root, &project).await.expect("resume");
    assert_eq!(saved.journal.restored, saved.journal.requests.len());
    saved.journal.requests
}

async fn last_change(home: &Path, port: u16) -> Vec<Change> {
    let mut records = requests(home, port).await;
    let latest = records.pop().expect("request");
    latest.changed.expect("comparison")
}

async fn workspace(name: &str) -> PathBuf {
    let home = directory(name).await;
    for path in ["extensions/listeners", "work/.git"] {
        let folder = home.join(path);
        fs::create_dir_all(folder).await.expect("folder");
    }
    let large = format!("{SENTINEL} \"quoted\" \u{754c}\n").repeat(1000);
    let text = home.join("work/large.txt");
    fs::write(text, large).await.expect("large file");
    let rules = home.join("work/AGENTS.md");
    fs::write(rules, SENTINEL).await.expect("instructions");
    home
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn process_restarts_keep_the_prefix_and_identify_changes() {
    let (server, port) = listen().await;
    let home = workspace("restart").await;
    let missed = Some(0);
    let tool_turn = async {
        call_tools(&server).await;
        answer(&server, missed).await
    };
    let first = restart(&home, port, "first", tool_turn).await;
    assert!(first.len() > 1_000_000);

    let unreported = answer(&server, None);
    let second = restart(&home, port, "second", unreported).await;
    assert_extends(&first, &second);
    let unchanged = last_change(&home, port).await;
    assert_eq!(unchanged, []);

    let rules = home.join("work/AGENTS.md");
    fs::write(&rules, "replaced").await.expect("instructions");
    let hit = Some(2048);
    let reported = answer(&server, hit);
    let third = restart(&home, port, "third", reported).await;
    let before = parse(&second);
    let after = parse(&third);
    assert_ne!(before.get("instructions"), after.get("instructions"));
    let edited = last_change(&home, port).await;
    let resolved = fs::canonicalize(&rules).await.expect("path");
    let path = resolved.display().to_string();
    assert_eq!(edited, [Change::Instructions { files: vec![path] }]);

    let tool = home.join("extensions/listeners/shout.gleam");
    let source = include_str!("fixtures/shout.gleam");
    fs::write(tool, source).await.expect("tool");
    let repeated = answer(&server, missed);
    restart(&home, port, "fourth", repeated).await;
    let registered = last_change(&home, port).await;
    assert_eq!(registered, [Change::Tools]);

    let config = home.join(".config/pank/config.gleam");
    let models = r#"import pank/config as c
pub fn settings() { c.Settings(..c.defaults(), models: [c.preset("codex/gpt-6.1-sol:high")]) }"#;
    fs::write(config, models).await.expect("config");
    let switched = answer(&server, None);
    restart(&home, port, "fifth", switched).await;
    let selected = last_change(&home, port).await;
    let model = Change::Model {
        from: "gpt-6.3-astra".to_owned(),
        to: "gpt-6.1-sol".to_owned(),
    };
    let reasoning = Change::Reasoning {
        from: "medium".to_owned(),
        to: "high".to_owned(),
    };
    assert_eq!(selected, [model, reasoning]);

    let records = requests(&home, port).await;
    let count = records.len();
    let worker = std::path::Path::new(env!("CARGO_BIN_EXE_pank"));
    pank::runtime::initialize(worker);
    let report = chat::cache_report(&records, count, None).await;
    let mut lines = report.lines();
    assert_eq!(lines.next(), Some("Request 1: usage not reported [saved]"));
    assert_eq!(
        lines.next(),
        Some("Request 2: input 4096, cached 0, written --, prefix unchanged [saved]")
    );
    assert_eq!(
        lines.next(),
        Some("Request 3: input 4096, cached --, written -- [saved]")
    );
    assert!(report.contains("AGENTS.md"));
    assert!(
        report.contains(
            "changed: model gpt-6.3-astra to gpt-6.1-sol, reasoning medium to high [saved]"
        )
    );
    let stored = serde_json::to_string(&records).expect("records");
    let file = home.join(".config/pank/logs/pank.jsonl");
    let logs = fs::read_to_string(file).await.expect("logs");
    for private in [SENTINEL, "replaced", "opaque", "Repeat text"] {
        assert!(!report.contains(private), "{private}");
        assert!(!stored.contains(private), "{private}");
        assert!(!logs.contains(private), "{private}");
    }
    fs::remove_dir_all(home).await.expect("cleanup");
}

async fn send(server: &net::TcpListener, conversation: &mut Conversation, text: &str) -> String {
    let port = server.local_addr().expect("address").port();
    let user = json!({"role":"user","content":text});
    conversation.history.push(user);
    let client = reqwest::Client::new();
    let worker = std::path::Path::new(env!("CARGO_BIN_EXE_pank"));
    pank::runtime::initialize(worker);
    let provider = provider::preset("codex/gpt-6.3-astra:medium").expect("provider");
    let (sender, _receiver) = mpsc::channel(256);
    let local = Some(port);
    let cached: u32 = 2048;
    let expected = Some(cached);
    let window = std::num::NonZeroU32::new(272_000).expect("window");
    let request = chat::send(window, &client, local, &provider, conversation, &sender);
    let turn: BoxFuture<'_, Result<chat::Metrics, chat::Error>> = Box::pin(request);
    let reply = answer(server, expected);
    let (result, body) = tokio::join!(turn, reply);
    result.expect("turn");
    body
}

fn compared(conversation: &Conversation) -> &[Change] {
    let latest = conversation.journal.requests.last().expect("request");
    latest.changed.as_deref().expect("comparison")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resumed_request_matches_an_uninterrupted_continuation() {
    let (server, _) = listen().await;
    let root = directory("continuation").await;
    let key = "pank-stable".to_owned();
    let mut running = Conversation {
        cache_key: Some(key),
        journal: sessions::journal(&root, PROJECT, "one"),
        ..Conversation::default()
    };
    for index in 0..TOOLS {
        let id = format!("call-{index}");
        let call = json!({"type":"function_call","name":"read","call_id":id,"arguments":"{\"path\": \"a\"}"});
        let output = "line \u{754c}\t\n".repeat(1000);
        let result = json!({"type":"function_call_output","call_id":id,"output":output});
        running.history.extend([call, result]);
    }
    send(&server, &mut running, "first").await;
    sessions::flush(&mut running, false).await.expect("save");
    let mut resumed = sessions::load(&root, PROJECT, "one").await.expect("load");
    let uninterrupted = send(&server, &mut running, "next").await;
    let restarted = send(&server, &mut resumed, "next").await;
    assert_eq!(uninterrupted, restarted);
    assert_eq!(compared(&running), []);
    assert_eq!(compared(&resumed), []);
    fs::remove_dir_all(root).await.expect("cleanup");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn restoring_an_omitted_turn_restores_the_original_prefix() {
    let (server, _) = listen().await;
    let mut conversation = Conversation::default();
    send(&server, &mut conversation, "first").await;
    let original = send(&server, &mut conversation, "second").await;
    let archive = conversation.history.clone();
    context::select(&mut conversation, 1, false, 2);
    let shortened = send(&server, &mut conversation, "third").await;
    assert_eq!(compared(&conversation), [Change::History]);
    assert_eq!(
        parse(&shortened).get("tools"),
        parse(&original).get("tools")
    );
    context::select(&mut conversation, 1, true, 3);
    let restored = send(&server, &mut conversation, "fourth").await;
    let before = parse(&original);
    let after = parse(&restored);
    let prefix = before
        .get("input")
        .and_then(Value::as_array)
        .expect("input");
    let full = after.get("input").and_then(Value::as_array).expect("input");
    assert!(full.starts_with(prefix));
    assert_eq!(before.get("instructions"), after.get("instructions"));
    assert!(conversation.history.starts_with(&archive));
}
