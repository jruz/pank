use pank::{chat, context, jobs, provider, steering};
use std::fmt::Write as _;
use tokio::{
    io::{self, AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _},
    net,
    sync::mpsc,
};

async fn request(server: &net::TcpListener) -> net::TcpStream {
    let (socket, _) = server.accept().await.expect("accept");
    let mut reader = io::BufReader::new(socket);
    let mut headers = String::new();
    while !headers.ends_with("\r\n\r\n") {
        let size = reader.read_line(&mut headers).await.expect("read headers");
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
    reader.into_inner()
}

async fn worker(
    registry: &jobs::Registry,
    policy: Option<&std::path::Path>,
    delta: Option<&str>,
) -> (Result<chat::Metrics, chat::Error>, Vec<chat::Update>) {
    let server = net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = server.local_addr().expect("address").port();
    let tools = std::collections::BTreeSet::new();
    let steering = steering::Steering::default();
    let turn = chat::Turn {
        handlers: None,
        origin: pank::events::TurnOrigin::User,
        progress: None,
        registry,
        steering,
        context: std::num::NonZeroU32::new(272_000).expect("window"),
        refresh_min_tokens: 50_000,
        agent: chat::Agent::Delegated(&tools),
    };
    let (sender, mut updates) = mpsc::channel(8);
    let client = reqwest::Client::new();
    let worker = std::path::Path::new(env!("CARGO_BIN_EXE_pank"));
    pank::runtime::initialize(worker);
    let provider = provider::preset("codex/gpt-6.3-astra:medium").expect("provider");
    let mut input = context::Conversation::default();
    input
        .history
        .push(serde_json::json!({"role":"user","content":"report"}));
    let local = Some(port);
    let send = chat::send_with_handlers(&client, local, &provider, &mut input, &sender, turn);
    let serve = async {
        let mut socket = request(&server).await;
        if policy.is_some() {
            let started = jobs::dispatch(registry, policy, "tool", "{}").await;
            assert_eq!(started, "started");
        }
        let mut wire = String::from(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
        );
        if let Some(text) = delta {
            let event = serde_json::json!({"type":"response.output_text.delta","delta":text});
            write!(wire, "data: {event}\n\n").expect("delta");
        }
        let event = serde_json::json!({"type":"response.completed","response":{"output":[
            {"role":"developer","content":"private"},
            {"role":"assistant","content":"worker "},
            {"role":"assistant","content":[{"type":"output_text","text":"reply"},{"type":"output_text","text":"."}]}
        ]}});
        write!(wire, "data: {event}\n\n").expect("completion");
        let bytes = wire.as_bytes();
        socket.write_all(bytes).await.expect("reply");
    };
    let deadline = std::time::Duration::from_secs(60);
    let (result, ()) = tokio::time::timeout(deadline, async { tokio::join!(send, serve) })
        .await
        .expect("worker settlement");
    drop(sender);
    let mut events = Vec::new();
    while let Some(update) = updates.recv().await {
        events.push(update);
    }
    (result, events)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn worker_emits_completed_assistant_text_once_with_or_without_deltas() {
    let registry = jobs::Registry::default();
    let text = |value: &str| {
        let content = value.to_owned();
        chat::Update::MessageUpdate(content)
    };
    let whole = vec![
        chat::Update::MessageStart,
        text("worker reply."),
        chat::Update::MessageEnd,
    ];
    let separate = vec![
        chat::Update::MessageStart,
        text("worker "),
        chat::Update::MessageEnd,
        chat::Update::MessageStart,
        text("reply."),
        chat::Update::MessageEnd,
    ];
    for (delta, expected) in [(None, separate), (Some("worker reply."), whole)] {
        let (result, updates) = worker(&registry, None, delta).await;
        result.expect("completed worker");
        assert_eq!(updates, expected);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failed_completion_policy_fails_only_the_owning_turn() {
    let pid = std::process::id();
    let root = std::env::temp_dir().join(format!("pank-worker-delivery-{pid}"));
    tokio::fs::create_dir(&root).await.expect("directory");
    let path = root.join("agent.gleam");
    let registry = jobs::Registry::default();
    let file = path.as_path();
    let source = Some(file);
    for (response, reason) in [
        ("d.Num(42)", "invalid type"),
        (r#"d.Obj([d.Field("bad",d.Flag(True))])"#, "bad"),
    ] {
        let policy=include_str!("../extensions/src/agent.gleam").replace("command(route, args)",r#"d.Parsed("{\"op\":\"launch\",\"mode\":\"single\",\"interval_ms\":5000,\"request\":{\"commands\":[{\"command\":\"true\"}]}}")"#).replace("d.Str(feedback(data))",r#"d.Str("started")"#).replace("t.JobComplete(row, _) -> {",&format!("t.JobComplete(_, \"single\") -> {response} t.JobComplete(row, _) -> {{"));
        tokio::fs::write(&path, policy).await.expect("policy");
        let (result, _) = worker(&registry, source, None).await;
        jobs::shutdown(&registry).await.expect("job shutdown");
        let error = result.expect_err("job policy failure").to_string();
        assert!(error.contains("job-complete"), "{error}");
        assert!(error.contains(reason), "{error}");
    }
    tokio::fs::remove_dir_all(root).await.expect("cleanup");
    let (retry, _) = worker(&registry, None, None).await;
    retry.expect("failure already delivered");
}
