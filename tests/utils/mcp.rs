use serde_json::json;
use tokio::{
    io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader},
    net,
};

pub const KEY: &str = "fixture-remote-key";

fn result(body: &serde_json::Value) -> Option<serde_json::Value> {
    let method = body.get("method").and_then(serde_json::Value::as_str)?;
    match method {
        "initialize" => Some(json!({
            "protocolVersion":"2025-06-18",
            "capabilities":{"tools":{}},
            "serverInfo":{"name":"remote","version":"1"}
        })),
        "tools/list" => Some(json!({"tools":[{"name":"time","inputSchema":{"type":"object"}}]})),
        "tools/call" => Some(json!({"content":[],"structuredContent":{"time":"noon"}})),
        _ => None,
    }
}

async fn respond(socket: net::TcpStream) {
    let mut reader = BufReader::new(socket);
    let mut headers = String::new();
    while !headers.ends_with("\r\n\r\n") {
        let size = reader.read_line(&mut headers).await.expect("headers");
        assert_ne!(size, 0);
    }
    let response = if headers.starts_with("POST /mcp ") {
        assert!(headers.contains(&format!("authorization: Bearer {KEY}\r\n")));
        assert!(headers.contains("x-team: pank\r\n"));
        let body = super::accounts::body(&mut reader, &headers).await;
        match result(&body) {
            Some(value) => {
                let text = json!({"jsonrpc":"2.0","id":body.get("id"),"result":value}).to_string();
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                    text.len()
                )
            }
            None => {
                "HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned()
            }
        }
    } else {
        "HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            .to_owned()
    };
    let bytes = response.as_bytes();
    reader.get_mut().write_all(bytes).await.expect("response");
}

pub async fn server(listener: &net::TcpListener) -> ! {
    loop {
        let (socket, _) = listener.accept().await.expect("server");
        respond(socket).await;
    }
}

fn offered(body: &serde_json::Value) -> String {
    body.get("tools")
        .and_then(serde_json::Value::as_array)
        .expect("tools")
        .iter()
        .filter_map(|tool| tool.get("name").and_then(serde_json::Value::as_str))
        .filter(|name| {
            ["fixture_", "remote_", "broken_"]
                .iter()
                .any(|server| name.starts_with(server))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub async fn fixture(server: &net::TcpListener) {
    for id in 0.. {
        let (socket, body, _) = super::capture(server).await;
        let serialized = body.to_string();
        assert!(!serialized.contains(KEY) && !serialized.contains("fixture-mcp-key"));
        let message = super::messenger::latest(&body);
        let text = match message.as_str() {
            super::BUILD => "call fixture_echo_text worker".to_owned(),
            super::REVIEW => "offered".to_owned(),
            _ => message,
        };
        if let Some(request) = text.strip_prefix("call ") {
            let (name, value) = request.split_once(' ').expect("call");
            super::exa::call(socket, id, name, &json!({"text":value})).await;
        } else if let Some(task) = text.strip_prefix("delegate ") {
            let phase = if task == "offered" { 2_u8 } else { 1_u8 };
            let arguments = json!({"role":"researcher","phase":phase});
            super::exa::call(socket, id, "subagents_spawn", &arguments).await;
        } else if text == "offered" {
            let reply = format!("offered: {}.", offered(&body));
            super::respond(socket, &reply).await;
        } else {
            let line = text.replace('\n', " + ").replace('"', "'");
            super::respond(socket, &format!("noted: {line}")).await;
        }
    }
}
