use super::{capture, net};
use tokio::io::AsyncWriteExt as _;

async fn respond(mut socket: net::TcpStream, output: &serde_json::Value, cached: u32) {
    let completed = serde_json::json!({"type":"response.completed","response":{
        "usage":{"input_tokens":100_000_u32,"input_tokens_details":{"cached_tokens":cached}},
        "output":[output]}});
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {completed}\n\n"
    );
    let bytes = response.as_bytes();
    socket.write_all(bytes).await.expect("cache response");
}

pub async fn fixture(server: &net::TcpListener) {
    let call = serde_json::json!({"type":"function_call","name":"read","call_id":"read","arguments":"{\"path\":\"example.txt\"}"});
    let first = serde_json::json!({"role":"assistant","content":"first cached"});
    let (socket, _, _) = capture(server).await;
    respond(socket, &call, 0).await;
    let (continued, original, _) = capture(server).await;
    respond(continued, &first, 75_000).await;
    let (restarted, resumed, _) = capture(server).await;
    let input = |body: &serde_json::Value| {
        body.get("input")
            .and_then(serde_json::Value::as_array)
            .cloned()
            .expect("input")
    };
    assert!(!input(&resumed).starts_with(&input(&original)));
    assert!(
        input(&resumed)
            .first()
            .expect("reference")
            .to_string()
            .contains("first cached")
    );
    assert_ne!(resumed.get("instructions"), original.get("instructions"));
    let second = serde_json::json!({"role":"assistant","content":"second cached"});
    respond(restarted, &second, 0).await;
    for (text, cached) in [
        ("third cached", 50_000),
        ("fresh start", 0),
        ("fresh miss", 0),
        ("picked up", 0),
    ] {
        let (next, _, _) = capture(server).await;
        let reply = serde_json::json!({"role":"assistant","content":text});
        respond(next, &reply, cached).await;
    }
}
