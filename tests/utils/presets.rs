use super::{io, net, wait_for_terminal};
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _};

async fn status(mut socket: net::TcpStream, index: usize) {
    match index {
        0 => wait_for_terminal("startup-status").await,
        1 => wait_for_terminal("stale-status").await,
        _ => {}
    }
    let used: u32 = match index {
        0 => 25,
        1 => 99,
        _ => 60,
    };
    let short_seconds: u32 = 18_000;
    let long_seconds: u32 = 604_800;
    let weekly_used: u32 = 10;
    let body = serde_json::json!({"rate_limit":{
        "primary_window":{"limit_window_seconds":short_seconds,"used_percent":used,"reset_at":null},
        "secondary_window":{"limit_window_seconds":long_seconds,"used_percent":weekly_used,"reset_at":null}
    }})
    .to_string();
    let reply = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let bytes = reply.as_bytes();
    let outcome = socket.write_all(bytes).await;
    let disconnected = outcome.as_ref().is_err_and(|error| {
        matches!(
            error.kind(),
            std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::ConnectionReset
        )
    });
    assert!(outcome.is_ok() || disconnected, "{outcome:?}");
    let marker = format!("status-{index}-sent");
    let home = std::env::var_os("PANK_TEST_HOME").expect("fixture home");
    let root = std::path::PathBuf::from(home);
    let file = root.join(marker);
    tokio::fs::write(file, "").await.expect("status marker");
}

async fn respond(mut socket: net::TcpStream, text: &str, input: u32, cached: Option<u32>) {
    let completed = serde_json::json!({"type":"response.completed","response":{
        "usage":{"input_tokens":input,"input_tokens_details":{"cached_tokens":cached}},
        "output":[{"role":"assistant","content":text}]}});
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {completed}\n\n"
    );
    let bytes = response.as_bytes();
    socket.write_all(bytes).await.expect("preset response");
}

pub async fn fixture(server: &net::TcpListener) {
    let mut statuses = 0;
    let mut requests: usize = 0;
    let mut tasks = Vec::new();
    'connections: loop {
        let (connection, _) = server.accept().await.expect("preset connection");
        let mut reader = io::BufReader::new(connection);
        let mut headers = String::new();
        while !headers.ends_with("\r\n\r\n") {
            let received = reader.read_line(&mut headers).await.expect("headers");
            let cancelled = received == 0;
            if cancelled {
                continue 'connections;
            }
        }
        assert!(!headers.to_lowercase().contains("authorization:"));
        if headers.starts_with("GET /backend-api/wham/usage ") {
            let home = std::env::var_os("PANK_TEST_HOME").expect("fixture home");
            let root = std::path::PathBuf::from(home);
            let marker = format!("status-{statuses}-started");
            let file = root.join(marker);
            tokio::fs::write(file, "")
                .await
                .expect("status started marker");
            let socket = reader.into_inner();
            let response = status(socket, statuses);
            let task = tokio::spawn(response);
            tasks.push(task);
            statuses += 1;
            continue;
        }
        assert!(headers.starts_with("POST /backend-api/codex/responses "));
        let length: usize = headers
            .lines()
            .find_map(|line| line.strip_prefix("content-length: "))
            .expect("length")
            .parse()
            .expect("bytes");
        let mut body = vec![0; length];
        reader.read_exact(&mut body).await.expect("body");
        let body: serde_json::Value = serde_json::from_slice(&body).expect("json");
        verify_request(&body, requests);
        if requests == 0 {
            let home = std::env::var_os("PANK_TEST_HOME").expect("fixture home");
            let root = std::path::PathBuf::from(home);
            assert!(root.join("startup-status").exists());
            let response = async move {
                wait_for_terminal("finish-first").await;
                let socket = reader.into_inner();
                let cached = Some(50_000);
                respond(socket, "first complete", 200_000, cached).await;
            };
            let task = tokio::spawn(response);
            tasks.push(task);
        } else {
            let socket = reader.into_inner();
            let text = match requests {
                1 => "second complete",
                2 => "third complete",
                _ => "fourth complete",
            };
            let (input, cached) = match requests {
                1 => (100_000, Some(0)),
                2 => (136_000, Some(34_000)),
                _ => (68_000, None),
            };
            respond(socket, text, input, cached).await;
        }
        requests += 1;
        if requests == 4 {
            for task in tasks {
                task.await.expect("preset response task");
            }
            return;
        }
    }
}

fn verify_request(body: &serde_json::Value, index: usize) {
    let presets = [
        ("gpt-6.1-sol", "medium"),
        ("gpt-6.1-terra", "xhigh"),
        ("gpt-6.3-astra", "persistent"),
        ("gpt-6.3-astra", "experimental"),
    ];
    let (model, effort) = presets.get(index).expect("expected model request");
    assert_eq!(body.get("model").expect("model"), model);
    assert_eq!(body.pointer("/reasoning/effort").expect("effort"), effort);
    let input = body.get("input").expect("input");
    if index == 0 {
        assert_eq!(input.as_array().expect("first input").len(), 1);
        return;
    }
    let transcript = input.to_string();
    assert!(transcript.contains("first"));
    assert!(transcript.contains("first complete"));
    assert!(transcript.contains("draft"));
    if index == 2 {
        assert!(transcript.contains("second complete"));
    }
}
