use super::accounts;
use serde_json::json;
use std::path;
use tokio::{
    io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader},
    net,
};

pub fn prepare(home: &path::Path, port: u16) {
    accounts::prepare(home, port);
    let base = format!("http://127.0.0.1:{port}");
    let release = format!("{base}/release");
    let catalog = format!("{base}/models?client_version=");
    let settings = include_str!("../../extensions/src/providers/codex/models.gleam")
        .replace(
            "https://api.github.com/repos/openai/codex/releases/latest",
            &release,
        )
        .replace(
            "https://chatgpt.com/backend-api/codex/models?client_version=",
            &catalog,
        );
    let directory = home.join("extensions/providers/codex");
    std::fs::create_dir_all(&directory).expect("provider handlers");
    let file = directory.join("models.gleam");
    std::fs::write(file, settings).expect("discovery settings");
}

fn model(slug: &str, window: u32, largest: u32, efforts: &[&str]) -> serde_json::Value {
    let levels = efforts
        .iter()
        .map(|effort| json!({"effort":effort,"description":effort}))
        .collect::<Vec<_>>();
    json!({
        "slug":slug,
        "context_window":window,
        "max_context_window":largest,
        "supported_in_api":true,
        "default_reasoning_level":efforts.first(),
        "supported_reasoning_levels":levels,
        "service_tiers":[{"id":"priority"}],
        "visibility":"list"
    })
}

fn catalog(updated: bool) -> String {
    let largest = if updated { 400_000 } else { 300_000 };
    let mut models = vec![
        model("gpt-6.3-astra", 272_000, 128_000, &["low", "medium"]),
        model("gpt-7-nova", 272_000, largest, &["swift", "deep"]),
        json!({"slug":"gpt-broken","supported_in_api":true}),
        json!({"slug":"gpt-private","supported_in_api":false}),
    ];
    if updated {
        models.remove(0);
        *models
            .first_mut()
            .expect("nova")
            .get_mut("default_reasoning_level")
            .expect("default effort") = json!("deep");
    }
    json!({"models":models}).to_string()
}

fn release(headers: &str, requests: usize) -> String {
    assert!(!headers.contains("authorization: "), "{headers}");
    assert!(
        headers.contains("user-agent: codex_cli_rs\r\n"),
        "{headers}"
    );
    if requests == 0 {
        return "503 Service Unavailable\r\n\r\n".to_owned();
    }
    let body = json!({"tag_name":"rust-v0.177.1"});
    format!("200 OK\r\nContent-Type: application/json; charset=utf-8\r\n\r\n{body}")
}

fn models(headers: &str) -> String {
    if headers.starts_with("GET /local/models?client_version=0.177.1 ") {
        assert!(!headers.contains("authorization: "), "{headers}");
        assert!(!headers.contains("chatgpt-account-id: "), "{headers}");
    } else {
        assert!(headers.starts_with("GET /models?client_version=0.177.1 "));
        accounts::authorized(headers);
    }
    assert!(
        headers.contains("originator: codex_cli_rs\r\n"),
        "{headers}"
    );
    assert!(headers.contains("user-agent: codex_cli_rs/0.177.1\r\n"));
    let home = std::env::var_os("PANK_TEST_HOME").expect("fixture home");
    let root = path::PathBuf::from(home);
    if root.join("models-denied").exists() {
        return "403 Forbidden\r\n\r\n".to_owned();
    }
    let updated = root.join("models-updated").exists();
    let body = catalog(updated);
    format!("200 OK\r\nContent-Type: application/json\r\n\r\n{body}")
}

async fn answer(reader: &mut BufReader<net::TcpStream>, headers: &str) -> String {
    let request = accounts::body(reader, headers).await;
    let field = |pointer| {
        let value = request.pointer(pointer);
        value.and_then(serde_json::Value::as_str).expect("field")
    };
    let model = field("/model");
    match model {
        "gpt-6.2-sol" => {
            assert_eq!(
                request.get("reasoning").expect("reasoning"),
                &json!({"effort":"low"})
            );
            assert_eq!(field("/text/verbosity"), "low");
            assert!(request.get("service_tier").is_none());
        }
        "gpt-6.3-astra" => {
            assert_eq!(
                request.get("reasoning").expect("reasoning"),
                &json!({"effort":"high","summary":"auto"})
            );
            assert_eq!(field("/text/verbosity"), "medium");
            assert_eq!(field("/service_tier"), "priority");
        }
        _ => {
            assert!(request.pointer("/reasoning/summary").is_none());
            assert!(request.get("text").is_none());
            assert!(request.get("service_tier").is_none());
        }
    }
    let text = format!(
        "{} at {} heard {}",
        field("/model"),
        field("/reasoning/effort"),
        super::messenger::latest(&request)
    );
    let completed = json!({"type":"response.completed","response":{"output":[{"role":"assistant","content":text}]}});
    format!("200 OK\r\nContent-Type: text/event-stream\r\n\r\ndata: {completed}\n\n")
}

pub async fn fixture(server: &net::TcpListener) -> ! {
    let mut releases = 0;
    loop {
        let (socket, _) = server.accept().await.expect("request");
        let mut reader = BufReader::new(socket);
        let mut headers = String::new();
        while !headers.ends_with("\r\n\r\n") {
            assert_ne!(reader.read_line(&mut headers).await.expect("headers"), 0);
        }
        let content = if headers.starts_with("GET /release ")
            || headers.starts_with("GET /local/release ")
        {
            let reply = release(&headers, releases);
            releases += 1;
            reply
        } else if headers.starts_with("GET /models?") || headers.starts_with("GET /local/models?") {
            models(&headers)
        } else if headers.starts_with("GET /usage ") {
            let quota = accounts::quota("home");
            format!("200 OK\r\nContent-Type: application/json\r\n\r\n{quota}")
        } else {
            answer(&mut reader, &headers).await
        };
        let response = format!(
            "HTTP/1.1 {}",
            content.replacen("\r\n", "\r\nConnection: close\r\n", 1)
        );
        let bytes = response.as_bytes();
        reader.get_mut().write_all(bytes).await.expect("response");
    }
}
