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

pub fn prepare(home: &path::Path) {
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
}

pub fn active(headers: &str) -> &'static str {
    assert!(!headers.contains("authorization:"));
    assert!(!headers.contains("chatgpt-account-id:"));
    let home = std::env::var_os("PANK_TEST_HOME").expect("fixture home");
    let file = path::PathBuf::from(home).join(".config/pank/auth.json");
    let data = std::fs::read(file).expect("fixture login");
    let saved: serde_json::Value = serde_json::from_slice(&data).expect("fixture JSON");
    let active = saved.get("access_token").expect("fixture access token");
    ["home", "work"]
        .into_iter()
        .find(|name| login(name, "fresh").get("access_token") == Some(active))
        .expect("a fresh active fixture login")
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
    let account = active(headers);
    if headers.starts_with("GET /user/balance ") {
        let balance = json!({"is_available":true,"balance_infos":[
            {"currency":"CNY","total_balance":"20.00"},
            {"currency":"USD","total_balance":"11.83"}
        ]});
        return format!("Content-Type: application/json\r\n\r\n{balance}");
    }
    if headers.starts_with("POST /responses ") {
        let request = body(reader, headers).await;
        assert_eq!(request.get("model").expect("model"), "deepseek-flash");
        let completed = json!({"type":"response.completed","response":{
            "output":[{"role":"assistant","content":"metered response"}],
            "usage":{"input_tokens":200_000_u32,"input_tokens_details":{"cached_tokens":50_000_u32},"output_tokens":12_345_u32}
        }});
        return format!("Content-Type: text/event-stream\r\n\r\ndata: {completed}\n\n");
    }
    if headers.starts_with("GET /backend-api/wham/usage ") {
        return format!("Content-Type: application/json\r\n\r\n{}", quota(account));
    }
    assert!(
        headers.starts_with("POST /backend-api/codex/responses "),
        "{headers}"
    );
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
