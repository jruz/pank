use super::{io, net, respond, wait_for_terminal};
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

pub async fn fixture(server: &net::TcpListener) {
    let mut statuses = 0;
    let mut requests: usize = 0;
    let mut tasks = Vec::new();
    loop {
        let (connection, _) = server.accept().await.expect("preset connection");
        let mut reader = io::BufReader::new(connection);
        let mut headers = String::new();
        while !headers.ends_with("\r\n\r\n") {
            assert_ne!(reader.read_line(&mut headers).await.expect("headers"), 0);
        }
        assert!(!headers.to_lowercase().contains("authorization:"));
        if headers.starts_with("GET /status ") {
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
        assert!(headers.starts_with("POST /codex/responses "));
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
                respond(socket, "first complete").await;
            };
            let task = tokio::spawn(response);
            tasks.push(task);
        } else {
            let socket = reader.into_inner();
            let text = if requests == 1 {
                "second complete"
            } else {
                "third complete"
            };
            respond(socket, text).await;
        }
        requests += 1;
        if requests == 3 {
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
        ("gpt-6.1-terra", "high"),
        ("gpt-6.3-astra", "medium"),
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
