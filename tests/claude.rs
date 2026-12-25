use pank::{
    chat,
    context::Conversation,
    provider,
    requests::{self, Record},
};
use serde_json::{Value, json};
use tokio::{
    io::{self, AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _},
    net,
    sync::mpsc,
};

const ANSWER: &str = include_str!("fixtures/claude/answer.json");
const OVERLOADED: &str = include_str!("fixtures/claude/overloaded.json");
const REFUSAL: &str = include_str!("fixtures/claude/refusal.json");
const TOOLS: &str = include_str!("fixtures/claude/tools.json");
const CLAUDE: &str = "anthropic/claude-opus-5-6:high";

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
    let selected = provider::preset(preset).expect("preset");
    let (sender, mut receiver) = mpsc::channel(256);
    let local = Some(port);
    let result = chat::send(&client, local, &selected, conversation, &sender).await;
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
            if let chat::Update::Text(text) = update {
                let delta = text.as_str();
                return Some(delta);
            }
            None
        })
        .collect()
}

#[tokio::test]
async fn claude_streams_text_and_replays_tool_calls() {
    let server = listen().await;
    let mut conversation = Conversation::default();
    let replies = async {
        let tools = frames(TOOLS);
        let first = exchange(&server, tools).await;
        let answer = frames(ANSWER);
        let second = exchange(&server, answer).await;
        (first, second)
    };
    let request = turn(&server, CLAUDE, &mut conversation, "probe");
    let (((headers, first), (_, second)), (result, updates)) = tokio::join!(replies, request);
    let metrics = result.expect("reply");

    assert!(headers.starts_with("POST /v1/messages HTTP/1.1"));
    assert!(headers.contains("anthropic-version: 2026-10-21"));
    assert_eq!(field(&first, "/model"), "claude-opus-5-6");
    assert_eq!(field(&first, "/output_config/effort"), "high");
    assert_eq!(field(&first, "/cache_control/ttl"), "1h");
    let prompt = json!([{"role":"user","content":[{"type":"text","text":"probe"}]}]);
    assert_eq!(field(&first, "/messages"), &prompt);
    let tool = field(&first, "/tools/0");
    assert!(field(tool, "/name").is_string());
    assert_eq!(field(tool, "/input_schema/type"), "object");
    assert_eq!(tool.get("strict"), None);

    assert_eq!(
        streamed(&updates),
        ["Check", "ing \"both\"\n", "ans", "wer"]
    );

    assert_eq!(field(&second, "/tools"), field(&first, "/tools"));
    assert_eq!(field(&second, "/system"), field(&first, "/system"));
    assert_eq!(field(&second, "/messages/0"), field(&first, "/messages/0"));
    let called = json!({"role":"assistant","content":[
        {"type":"thinking","thinking":"Read both","signature":"signed=="},
        {"type":"redacted_thinking","data":"opaque"},
        {"type":"text","text":"Checking \"both\"\n"},
        {"type":"tool_use","id":"toolu_one","name":"read","input":{"path":"one.txt"}},
        {"type":"tool_use","id":"toolu_two","name":"usage_status","input":{}}
    ]});
    assert_eq!(field(&second, "/messages/1"), &called);
    let results = field(&second, "/messages/2/content")
        .as_array()
        .expect("results");
    let ids = results
        .iter()
        .map(|block| (field(block, "/type"), field(block, "/tool_use_id")))
        .collect::<Vec<_>>();
    let kind = json!("tool_result");
    let one = json!("toolu_one");
    let two = json!("toolu_two");
    assert_eq!(ids, [(&kind, &one), (&kind, &two)]);

    let usage = metrics.usage.expect("usage");
    assert_eq!(usage.input_tokens, 3100);
    assert_eq!(requests::cached(&usage), Some(3000));
    let details = usage.input_tokens_details.expect("details");
    assert_eq!(details.cache_write_tokens, Some(88));
    let changed = conversation
        .journal
        .requests
        .last()
        .and_then(|record: &Record| record.changed.as_ref())
        .expect("comparison");
    assert!(changed.is_empty(), "{changed:?}");
}

#[tokio::test]
async fn claude_history_moves_between_providers() {
    let server = listen().await;
    let mut conversation = Conversation::default();
    let replies = async {
        let tools = frames(TOOLS);
        exchange(&server, tools).await;
        let answer = frames(ANSWER);
        exchange(&server, answer).await;
    };
    let request = turn(&server, CLAUDE, &mut conversation, "probe");
    let ((), (result, _)) = tokio::join!(replies, request);
    result.expect("claude");

    let event = json!({"type":"response.completed","response":{"output":[
        {"type":"reasoning","summary":[]},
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
    let input = field(&body, "/input").as_array().expect("input");
    let kinds = input
        .iter()
        .filter_map(|item| item.get("type").and_then(Value::as_str))
        .collect::<Vec<_>>();
    assert_eq!(
        kinds,
        [
            "function_call",
            "function_call",
            "function_call_output",
            "function_call_output"
        ]
    );

    let answer = frames(ANSWER);
    let returned = exchange(&server, answer);
    let claude = turn(&server, CLAUDE, &mut conversation, "last");
    let ((_, resumed), (finished, _)) = tokio::join!(returned, claude);
    finished.expect("resumed");
    assert_eq!(field(&resumed, "/messages/1/content/0/type"), "thinking");
    let spoken = json!({"role":"assistant","content":[{"type":"text","text":"codex"}]});
    assert_eq!(field(&resumed, "/messages/5"), &spoken);
}

#[tokio::test]
async fn claude_sends_results_before_notes() {
    let server = listen().await;
    let mut conversation = Conversation::default();
    conversation.history.extend([
        json!({"role":"user","content":"start"}),
        json!({"type":"function_call","call_id":"a","name":"read","arguments":"{}"}),
        json!({"role":"developer","content":"note"}),
        json!({"type":"function_call_output","call_id":"a","output":"done"}),
    ]);
    let answer = frames(ANSWER);
    let reply = exchange(&server, answer);
    let request = turn(&server, CLAUDE, &mut conversation, "probe");
    let ((_, body), (result, _)) = tokio::join!(reply, request);
    result.expect("reply");
    let expected = json!([
        {"type":"tool_result","tool_use_id":"a","content":"done"},
        {"type":"text","text":"<developer-message>\nnote\n</developer-message>"},
        {"type":"text","text":"probe"}
    ]);
    assert_eq!(field(&body, "/messages/2/content"), &expected);
}

#[tokio::test]
async fn claude_reports_refusals_and_stream_errors() {
    for (fixture, reason) in [(REFUSAL, "Declined"), (OVERLOADED, "Overloaded")] {
        let server = listen().await;
        let mut conversation = Conversation::default();
        let stream = frames(fixture);
        let reply = exchange(&server, stream);
        let request = turn(&server, CLAUDE, &mut conversation, "probe");
        let (_, (result, _)) = tokio::join!(reply, request);
        let error = result.expect_err("failure").to_string();
        assert!(error.starts_with("anthropic stopped: "), "{error}");
        assert!(error.contains(reason), "{error}");
    }
}
