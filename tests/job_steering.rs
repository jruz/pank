use pank::{chat, context::Conversation, provider, steering};
use tokio::{
    io::{self, AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _},
    net,
    sync::mpsc,
};
async fn capture(server: &net::TcpListener) -> (net::TcpStream, serde_json::Value, String) {
    let (socket, _) = server.accept().await.expect("accept");
    let mut reader = io::BufReader::new(socket);
    let mut headers = String::new();
    while !headers.ends_with("\r\n\r\n") {
        let size = reader.read_line(&mut headers).await.expect("read headers");
        assert_ne!(size, 0);
    }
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn steering_reaches_provider_before_job_completion() {
    let worker = std::path::Path::new(env!("CARGO_BIN_EXE_pank"));
    pank::runtime::initialize(worker);
    let server = net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = server.local_addr().expect("address").port();
    let root = std::env::temp_dir().join(format!("pank-job-steering-{port}"));
    tokio::fs::create_dir(&root).await.expect("directory");
    let path = root.join("agent.gleam");
    let policy=include_str!("../extensions/src/agent.gleam").replace("command(route, args)",r#"d.Obj([d.Field("op",d.Str("launch")),d.Field("mode",d.Str("custom")),d.Field("interval_ms",d.Num(5000)),d.Field("request",d.Parsed("{\"commands\":[{\"command\":\"exec sleep 30\"}]}"))])"#).replace("d.Str(feedback(data))",r#"d.Str("started")"#).replace("t.JobComplete(row, _) -> {",r#"t.JobComplete(_, "custom") -> d.Obj([d.Field("model",d.Str("worker report"))]) t.JobComplete(row, _) -> {"#);
    tokio::fs::write(&path, policy).await.expect("policy");
    let registry = pank::jobs::Registry::default();
    let source = path.as_path();
    let file = Some(source);
    let started = pank::jobs::dispatch(&registry, file, "tool", "{}").await;
    assert_eq!(started, "started");
    let tools = std::collections::BTreeSet::new();
    let steering = steering::Steering::default();
    let sender = steering.clone();
    let initial = chat::Metrics::default();
    let (progress, mut rounds) = tokio::sync::watch::channel(initial);
    let turn = chat::Turn {
        context: std::num::NonZeroU32::new(272_000).expect("window"),
        refresh_min_tokens: 50_000,
        agent: chat::Agent::Delegated(&tools),
        origin: pank::events::TurnOrigin::User,
        registry: &registry,
        steering,
        handlers: None,
        progress: Some(progress),
    };
    let (updates, _receiver) = mpsc::channel(20);
    let mut input = Conversation::default();
    input
        .history
        .push(serde_json::json!({"role":"user","content":"original"}));

    let provider = provider::preset("codex/gpt-6.3-astra:medium").expect("provider");
    let client = reqwest::Client::new();
    let local = Some(port);
    let send = chat::send_with_handlers(&client, local, &provider, &mut input, &updates, turn);
    let serve = async {
        let (mut socket, _, _) = capture(&server).await;
        let event = serde_json::json!({"type":"response.completed","response":{"output":[{"role":"assistant","content":"waiting"}]}});
        let wire = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {event}\n\n"
        );
        let bytes = wire.as_bytes();
        socket.write_all(bytes).await.expect("reply");
        drop(socket);
        rounds.changed().await.expect("first round");
        let message = String::from("redirect");
        steering::push(&sender, message);
        let (_, body, _) = capture(&server).await;
        body
    };
    let deadline = std::time::Duration::from_secs(60);
    let result = tokio::time::timeout(deadline, async {
        tokio::select! {
            biased;
            result = send => Err(result),
            body = serve => Ok(body),
        }
    })
    .await;
    let pending = pank::jobs::pending(&registry).await;
    pank::jobs::shutdown(&registry).await.expect("shutdown");
    tokio::fs::remove_dir_all(root).await.expect("cleanup");
    let body = result
        .expect("steering before job completion")
        .expect("worker stopped");
    assert!(pending.is_none());
    assert_eq!(
        body.pointer("/input/2"),
        Some(&serde_json::json!({"role":"user","content":"redirect"}))
    );
}
