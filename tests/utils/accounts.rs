use base64::Engine as _;
use serde_json::json;
use std::path;
use tokio::{
    io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader},
    net,
};

fn token(account: &str, signature: &str) -> String {
    let payload = json!({
        "exp":u64::MAX,
        "https://api.openai.com/auth":{"chatgpt_account_id":format!("{account}-id")}
    });
    let text = payload.to_string();
    let encoded = base64::prelude::BASE64_URL_SAFE_NO_PAD.encode(text);
    format!("header.{encoded}.{signature}")
}

fn login(account: &str, signature: &str) -> serde_json::Value {
    json!({
        "access_token":token(account, signature),
        "refresh_token":format!("{account}-refresh")
    })
}

pub fn prepare(home: &path::Path, port: u16) {
    let directory = home.join(".config/pank");
    std::fs::create_dir_all(&directory).expect("credentials directory");
    let mut credentials = login("home", "fresh");
    let accounts = json!({"home":login("home", "stale"),"work":login("work", "fresh")});
    let fields = credentials.as_object_mut().expect("credentials");
    let field = "accounts".to_owned();
    fields.insert(field, accounts);
    let file = directory.join("auth.json");
    let content = credentials.to_string();
    std::fs::write(file, content).expect("credentials");
    let providers = home.join("extensions/providers");
    std::fs::create_dir_all(&providers).expect("providers");
    let provider = include_str!("../../extensions/src/providers/codex.gleam")
        .replace(
            "https://chatgpt.com/backend-api/codex/responses",
            &format!("http://127.0.0.1:{port}/responses"),
        )
        .replace(
            "https://chatgpt.com/backend-api/wham/usage",
            &format!("http://127.0.0.1:{port}/usage"),
        );
    let definition = providers.join("codex.gleam");
    std::fs::write(definition, provider).expect("provider");
}

pub fn authorized(headers: &str) -> &'static str {
    let account = ["home", "work"]
        .into_iter()
        .find(|name| headers.contains(&format!("chatgpt-account-id: {name}-id\r\n")))
        .expect("account header");
    let bearer = format!("authorization: Bearer {}\r\n", token(account, "fresh"));
    assert!(headers.contains(&bearer), "stale login for {account}");
    account
}

pub fn quota(account: &str) -> String {
    let used = if account == "home" { 25_u32 } else { 60_u32 };
    json!({"rate_limit":{
        "primary_window":{"limit_window_seconds":18_000_u32,"used_percent":used,"reset_at":4_000_000_000_u32},
        "secondary_window":null
    }})
    .to_string()
}

pub async fn body(reader: &mut BufReader<net::TcpStream>, headers: &str) -> serde_json::Value {
    let length = headers
        .lines()
        .find_map(|line| line.strip_prefix("content-length: "))
        .expect("length")
        .parse::<usize>()
        .expect("bytes");
    let mut data = vec![0; length];
    reader.read_exact(&mut data).await.expect("body");
    serde_json::from_slice(&data).expect("json")
}

async fn reply(reader: &mut BufReader<net::TcpStream>, headers: &str) -> String {
    let account = authorized(headers);
    if headers.starts_with("GET /usage ") {
        return format!("Content-Type: application/json\r\n\r\n{}", quota(account));
    }
    assert!(headers.starts_with("POST /responses "), "{headers}");
    let request = body(reader, headers).await;
    let text = format!("{account} heard {}", super::messenger::latest(&request));
    let completed = json!({"type":"response.completed","response":{"output":[{"role":"assistant","content":text}]}});
    format!("Content-Type: text/event-stream\r\n\r\ndata: {completed}\n\n")
}

pub async fn fixture(server: &net::TcpListener) -> ! {
    loop {
        let (socket, _) = server.accept().await.expect("request");
        let mut reader = BufReader::new(socket);
        let mut headers = String::new();
        while !headers.ends_with("\r\n\r\n") {
            assert_ne!(reader.read_line(&mut headers).await.expect("headers"), 0);
        }
        let content = reply(&mut reader, &headers).await;
        let response = format!("HTTP/1.1 200 OK\r\nConnection: close\r\n{content}");
        let bytes = response.as_bytes();
        reader.get_mut().write_all(bytes).await.expect("response");
    }
}
