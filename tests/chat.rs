use pank::chat;
use tokio::{
    io::{self, AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _},
    net, process,
    sync::mpsc,
};

async fn request(server: &net::TcpListener, expected: &serde_json::Value) -> net::TcpStream {
    let (socket, _) = server.accept().await.expect("accept");
    let mut reader = io::BufReader::new(socket);
    let mut headers = String::new();
    while !headers.ends_with("\r\n\r\n") {
        let size = reader.read_line(&mut headers).await.expect("read headers");
        assert_ne!(size, 0);
    }
    assert!(headers.starts_with("POST /codex/responses "));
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
    assert_eq!(data.get("input"), Some(expected));
    reader.into_inner()
}

async fn answer(server: &net::TcpListener, expected: &serde_json::Value, text: &str) {
    let mut socket = request(server, expected).await;
    let completed = serde_json::json!({"type":"response.completed","response":{"output":[{"role":"assistant","content":text}]}});
    let data = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {{\"type\":\"response.output_text.delta\",\"delta\":\"{text}\"}}\n\ndata: {completed}\n\n"
    );
    let bytes = data.as_bytes();
    socket.write_all(bytes).await.expect("write");
}

async fn fixture(server: &net::TcpListener, interactive: bool) {
    let first = serde_json::json!({"role":"user","content":"first"});
    let reply = serde_json::json!({"role":"assistant","content":"alpha"});
    let one = serde_json::json!([first]);
    answer(server, &one, "alpha").await;
    if interactive {
        let stalled = serde_json::json!([first,reply,{"role":"user","content":"stall"}]);
        let mut socket = request(server, &stalled).await;
        socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"waiting\"}\n\n").await.expect("stall");
        let closed = socket.read(&mut [0]).await.expect("disconnect");
        assert_eq!(closed, 0);
    }
    let two = serde_json::json!([first,reply,{"role":"user","content":"second"}]);
    answer(server, &two, "beta").await;
}

async fn turns(port: u16) {
    let client = reqwest::Client::new();
    let mut history = Vec::new();
    for (prompt, expected) in [("first", "alpha"), ("second", "beta")] {
        let user = serde_json::json!({"role":"user","content":prompt});
        history.push(user);
        let (sender, mut receiver) = mpsc::channel(8);
        let local = Some(port);
        chat::send(&client, local, &mut history, &sender)
            .await
            .expect("send");
        let reply = receiver.recv().await.expect("delta");
        assert_eq!(reply, expected);
    }
}

#[tokio::test]
async fn tool_continuation() {
    let server = net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = server.local_addr().expect("address").port();
    let user = serde_json::json!({"role":"user","content":"read"});
    let tool = serde_json::json!({"type":"function_call","call_id":"c1","name":"read","arguments":"{\"path\":\"src/lib.rs\"}"});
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
        let contents = include_str!("../src/lib.rs");
        let next = serde_json::json!([user,tool,{"type":"function_call_output","call_id":"c1","output":contents}]);
        answer(&server, &next, "done").await;
    };
    let client = reqwest::Client::new();
    let mut history = vec![user.clone()];
    let (sender, mut receiver) = mpsc::channel(8);
    let local = Some(port);
    let turn = chat::send(&client, local, &mut history, &sender);
    let ((), result) = tokio::join!(mock, turn);
    result.expect("tool");
    assert_eq!(receiver.recv().await.expect("notice"), "\n[read]\n");
    assert_eq!(receiver.recv().await.expect("answer"), "done");
}

#[tokio::test]
async fn chat_history() {
    let server = net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = server.local_addr().expect("address").port();
    tokio::join!(fixture(&server, false), turns(port));
}

#[tokio::test]
async fn terminal_chat() {
    use std::io::IsTerminal as _;
    let server = net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = server.local_addr().expect("address").port();
    let value = port.to_string();
    let mut child = process::Command::new(env!("CARGO_BIN_EXE_pank"));
    child.args(["--local-port", &value]).kill_on_drop(true);
    let status =
        if std::io::stdin().is_terminal() && std::env::args().any(|arg| arg == "--nocapture") {
            let ((), exit) = tokio::join!(fixture(&server, true), child.status());
            exit
        } else {
            let closed = std::process::Stdio::null();
            child.stdin(closed).status().await
        };
    assert!(status.expect("exit").success());
}
