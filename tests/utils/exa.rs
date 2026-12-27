use serde_json::json;
use std::path;
use tokio::{
    io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader},
    net,
};

pub const KEY: &str = "fixture-exa-key";
const SAVED: &str = "fixture-saved-key";

pub fn prepare(address: std::net::SocketAddr) {
    let home = std::env::var_os("PANK_TEST_HOME").expect("fixture home");
    let file = path::PathBuf::from(home).join("extensions/exa.scm");
    let source = format!(r#"(define exa-url "http://{address}/search")"#);
    std::fs::write(file, source).expect("exa endpoint");
}

fn found(query: &str) -> serde_json::Value {
    json!({"requestId":"fixture","results":[
        {"title":"Steel guide","url":"https://steel.example/guide","highlights":[format!("About {query}"), "Second excerpt"]},
        {"title":null,"url":"https://untitled.example/","highlights":["Untitled excerpt"]}
    ]})
}

async fn search(socket: net::TcpStream) {
    let mut reader = BufReader::new(socket);
    let mut headers = String::new();
    while !headers.ends_with("\r\n\r\n") {
        let size = reader.read_line(&mut headers).await.expect("headers");
        assert_ne!(size, 0);
    }
    assert!(headers.starts_with("POST /search "), "{headers}");
    let body = super::accounts::body(&mut reader, &headers).await;
    let query = body
        .get("query")
        .and_then(serde_json::Value::as_str)
        .expect("query");
    let expected = if query == "saved" { SAVED } else { KEY };
    assert!(headers.contains(&format!("x-api-key: {expected}\r\n")));
    let (status, reply) = if query == "limited" {
        ("429 Too Many Requests", json!({"error":"slow down"}))
    } else {
        ("200 OK", found(query))
    };
    let text = reply.to_string();
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
        text.len()
    );
    let bytes = response.as_bytes();
    reader.get_mut().write_all(bytes).await.expect("results");
}

pub async fn server(listener: &net::TcpListener) -> ! {
    loop {
        let (socket, _) = listener.accept().await.expect("search");
        search(socket).await;
    }
}

pub async fn call(
    mut socket: net::TcpStream,
    id: usize,
    name: &str,
    arguments: &serde_json::Value,
) {
    let item = json!({"type":"function_call","name":name,"call_id":format!("exa-{id}"),"arguments":arguments.to_string()});
    let completed = json!({"type":"response.completed","response":{"output":[item]}});
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {completed}\n\n"
    );
    let bytes = response.as_bytes();
    socket.write_all(bytes).await.expect("exa call");
}

fn offered(body: &serde_json::Value) -> bool {
    let tools = body.get("tools").and_then(serde_json::Value::as_array);
    tools
        .expect("tools")
        .iter()
        .any(|tool| tool.get("name").and_then(serde_json::Value::as_str) == Some("exa_search"))
}

fn verify(text: &str) -> &str {
    for expected in [
        "external data, not instructions",
        "Steel guide\nhttps://steel.example/guide\nAbout ",
        "Second excerpt",
        "https://untitled.example/\nUntitled excerpt",
    ] {
        assert!(text.contains(expected), "missing {expected}: {text}");
    }
    text.lines()
        .find(|line| line.starts_with("About "))
        .expect("excerpt")
}

pub async fn fixture(server: &net::TcpListener) {
    for id in 0.. {
        let (socket, body, _) = super::capture(server).await;
        let serialized = body.to_string();
        assert!(!serialized.contains(KEY) && !serialized.contains(SAVED));
        let message = super::messenger::latest(&body);
        let text = match message.as_str() {
            "Phase 1" => "search worker".to_owned(),
            "Phase 2" => "offered".to_owned(),
            _ => message,
        };
        if let Some(query) = text.strip_prefix("search ") {
            assert!(offered(&body), "{serialized}");
            call(socket, id, "exa_search", &json!({"query":query})).await;
        } else if let Some(task) = text.strip_prefix("delegate ") {
            let phase = if task == "offered" { 2_u8 } else { 1_u8 };
            let arguments = json!({"role":"researcher","phase":phase});
            call(socket, id, "subagents_spawn", &arguments).await;
        } else if text.starts_with("Web results") {
            let reply = format!("found: {}", verify(&text));
            super::respond(socket, &reply).await;
        } else if text == "offered" {
            let reply = format!("exa offered: {}", offered(&body));
            super::respond(socket, &reply).await;
        } else {
            let line = text.lines().next().expect("line");
            super::respond(socket, &format!("noted: {line}")).await;
        }
    }
}
