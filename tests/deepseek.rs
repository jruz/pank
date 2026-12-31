use pank::{chat, context::Conversation, provider, requests};
use serde_json::{Value, json};
use tokio::{
    io::{self, AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _},
    net,
    sync::mpsc,
};

const ANSWER: &str = include_str!("fixtures/deepseek/answer.json");
const FAILED: &str = include_str!("fixtures/deepseek/failed.json");
const INCOMPLETE: &str = include_str!("fixtures/deepseek/incomplete.json");
const TOOLS: &str = include_str!("fixtures/deepseek/tools.json");
const DEEPSEEK: &str = "deepseek/deepseek-flash:high";

fn frames(fixture: &str) -> String {
    let events: Vec<Value> = serde_json::from_str(fixture).expect("fixture");
    events
        .iter()
        .map(|event| {
            let kind = event.get("type").and_then(Value::as_str).expect("type");
            format!("event: {kind}\ndata: {event}\n\n")
        })
        .collect::<Vec<_>>()
        .concat()
}

async fn exchange(server: &net::TcpListener, stream: String) -> (String, Value) {
    let (socket, _) = server.accept().await.expect("request");
    let mut reader = io::BufReader::new(socket);
    let mut headers = String::new();
    while !headers.ends_with("\r\n\r\n") {
        assert_ne!(reader.read_line(&mut headers).await.expect("headers"), 0);
    }
    let length = headers
        .lines()
        .find_map(|line| line.strip_prefix("content-length: "))
        .expect("length")
        .parse::<usize>()
        .expect("bytes");
    let mut data = vec![0; length];
    reader.read_exact(&mut data).await.expect("body");
    let reply = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n{stream}"
    );
    let bytes = reply.as_bytes();
    reader.into_inner().write_all(bytes).await.expect("reply");
    let body = serde_json::from_slice(&data).expect("json");
    (headers, body)
}

async fn listen() -> net::TcpListener {
    net::TcpListener::bind("127.0.0.1:0").await.expect("bind")
}

async fn turn(
    server: &net::TcpListener,
    preset: &str,
    conversation: &mut Conversation,
    text: &str,
) -> (Result<chat::Metrics, chat::Error>, Vec<chat::Update>) {
    let port = server.local_addr().expect("address").port();
    let user = json!({"role":"user","content":text});
    conversation.history.push(user);
    let client = reqwest::Client::new();
    let worker = std::path::Path::new(env!("CARGO_BIN_EXE_pank"));
    pank::runtime::initialize(worker);
    let selected = provider::preset(preset).expect("preset");
    let (sender, mut receiver) = mpsc::channel(256);
    let local = Some(port);
    let window = std::num::NonZeroU32::new(272_000).expect("window");
    let result = chat::send(window, &client, local, &selected, conversation, &sender).await;
    drop(sender);
    let mut updates = Vec::new();
    while let Some(update) = receiver.recv().await {
        updates.push(update);
    }
    (result, updates)
}

fn field<'body>(body: &'body Value, path: &str) -> &'body Value {
    body.pointer(path).expect("field")
}

fn streamed(updates: &[chat::Update]) -> Vec<&str> {
    updates
        .iter()
        .filter_map(|update| {
            if let chat::Update::MessageUpdate(text) = update {
                let delta = text.as_str();
                return Some(delta);
            }
            None
        })
        .collect()
}

fn kinds(body: &Value) -> Vec<&str> {
    let input = field(body, "/input").as_array().expect("input");
    input
        .iter()
        .map(|item| {
            let role = item.get("role").and_then(Value::as_str);
            let kind = item.get("type").and_then(Value::as_str);
            role.or(kind).expect("kind")
        })
        .collect()
}

async fn use_tools(
    server: &net::TcpListener,
    conversation: &mut Conversation,
) -> (Value, Value, chat::Metrics, Vec<chat::Update>) {
    let replies = async {
        let tools = frames(TOOLS);
        let (_, first) = exchange(server, tools).await;
        let answer = frames(ANSWER);
        let (_, second) = exchange(server, answer).await;
        (first, second)
    };
    let request = turn(server, DEEPSEEK, conversation, "probe");
    let ((first, second), (result, updates)) = tokio::join!(replies, request);
    let metrics = result.expect("reply");
    (first, second, metrics, updates)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deepseek_streams_text_and_replays_tool_calls() {
    let server = listen().await;
    let mut conversation = Conversation::default();
    let (first, second, metrics, updates) = use_tools(&server, &mut conversation).await;

    assert_eq!(field(&first, "/model"), "deepseek-flash");
    assert_eq!(field(&first, "/reasoning/effort"), "high");
    assert_eq!(
        streamed(&updates),
        ["Check", "ing \"both\"\n", "ans", "wer"]
    );
    assert_eq!(field(&second, "/tools"), field(&first, "/tools"));
    assert_eq!(field(&second, "/input/0"), field(&first, "/input/0"));
    assert_eq!(
        kinds(&second),
        [
            "user",
            "reasoning",
            "assistant",
            "function_call",
            "function_call",
            "function_call_output",
            "function_call_output"
        ]
    );
    assert_eq!(field(&second, "/input/1/content/0/text"), "Read both");
    let called = json!({
        "type":"function_call",
        "call_id":"call_one",
        "name":"read",
        "arguments":"{\"path\": \"one.txt\"}"
    });
    assert_eq!(field(&second, "/input/3"), &called);
    assert_eq!(field(&second, "/input/5/call_id"), "call_one");
    assert_eq!(field(&second, "/input/6/call_id"), "call_two");

    let usage = metrics.usage.expect("usage");
    assert_eq!(requests::input(&usage), Some(3100));
    assert_eq!(requests::cached(&usage), Some(3000));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deepseek_history_moves_between_providers() {
    let server = listen().await;
    let mut conversation = Conversation::default();
    use_tools(&server, &mut conversation).await;

    let event = json!({"type":"response.completed","response":{"output":[
        {"type":"reasoning","summary":[],"encrypted_content":"opaque"},
        {"type":"message","role":"assistant","content":[{"type":"output_text","text":"codex"}]}
    ]}});
    let completed = format!("data: {event}\n\n");
    let reply = exchange(&server, completed);
    let codex = turn(
        &server,
        "codex/gpt-6.3-astra:medium",
        &mut conversation,
        "next",
    );
    let ((_, body), (switched, _)) = tokio::join!(reply, codex);
    switched.expect("codex");
    let sent = kinds(&body);
    assert!(!sent.contains(&"reasoning"), "{sent:?}");
    assert!(!sent.contains(&"provider_block"), "{sent:?}");
    assert_eq!(body.pointer("/input/1/id"), None);

    let answer = frames(ANSWER);
    let returned = exchange(&server, answer);
    let deepseek = turn(&server, DEEPSEEK, &mut conversation, "last");
    let ((_, resumed), (finished, _)) = tokio::join!(returned, deepseek);
    finished.expect("resumed");
    let reasoning = kinds(&resumed)
        .into_iter()
        .filter(|kind| *kind == "reasoning")
        .count();
    assert_eq!(reasoning, 1);
    assert_eq!(field(&resumed, "/input/1/content/0/text"), "Read both");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deepseek_sends_results_before_notes() {
    let server = listen().await;
    let mut conversation = Conversation::default();
    conversation.history.extend([
        json!({"role":"user","content":"start"}),
        json!({"type":"function_call","call_id":"a","name":"read","arguments":"{}"}),
        json!({"type":"function_call","call_id":"b","name":"read","arguments":"{}"}),
        json!({"role":"developer","content":"first note"}),
        json!({"type":"function_call_output","call_id":"b","output":"done"}),
        json!({"role":"developer","content":"second note"}),
        json!({"type":"function_call_output","call_id":"a","output":"done"}),
    ]);
    let answer = frames(ANSWER);
    let reply = exchange(&server, answer);
    let request = turn(&server, DEEPSEEK, &mut conversation, "probe");
    let ((_, body), (result, _)) = tokio::join!(reply, request);
    result.expect("reply");
    assert_eq!(
        kinds(&body),
        [
            "user",
            "function_call",
            "function_call",
            "function_call_output",
            "function_call_output",
            "developer",
            "developer",
            "user"
        ]
    );
    assert_eq!(field(&body, "/input/5/content"), "first note");
    assert_eq!(field(&body, "/input/6/content"), "second note");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deepseek_reports_failed_and_cut_off_replies() {
    for (fixture, reason) in [(FAILED, "Overloaded"), (INCOMPLETE, "max_output_tokens")] {
        let server = listen().await;
        let mut conversation = Conversation::default();
        let stream = frames(fixture);
        let reply = exchange(&server, stream);
        let request = turn(&server, DEEPSEEK, &mut conversation, "probe");
        let (_, (result, _)) = tokio::join!(reply, request);
        let error = result.expect_err("failure").to_string();
        assert!(error.starts_with("deepseek stopped: "), "{error}");
        assert!(error.contains(reason), "{error}");
    }
}
