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
    let mut expected = input(&original);
    expected.push(first);
    expected.push(serde_json::json!({"role":"user","content":"second"}));
    assert_eq!(input(&resumed), expected);
    assert_ne!(resumed.get("instructions"), original.get("instructions"));
    let second = serde_json::json!({"role":"assistant","content":"second cached"});
    respond(restarted, &second, 0).await;
    for (text, cached) in [
        ("third cached", 50_000),
        ("fresh start", 0),
        ("fresh miss", 0),
    ] {
        let (next, _, _) = capture(server).await;
        let reply = serde_json::json!({"role":"assistant","content":text});
        respond(next, &reply, cached).await;
    }
    for (prompt, earlier, answer) in [
        ("continue after expiry", "fresh miss", "picked up"),
        ("switch models", "picked up", "switched models"),
    ] {
        let (next, request, _) = capture(server).await;
        let messages = input(&request);
        let pair = messages.as_slice();
        let [reference, current] =
            <&[serde_json::Value; 2]>::try_from(pair).expect("reference and prompt");
        let text = reference
            .get("content")
            .and_then(serde_json::Value::as_str)
            .expect("reference");
        for previous in ["## Conversation", "fresh start", earlier] {
            assert!(text.contains(previous), "{text}");
        }
        assert_eq!(
            current,
            &serde_json::json!({"role":"user","content":prompt})
        );
        let reply = serde_json::json!({"role":"assistant","content":answer});
        respond(next, &reply, 0).await;
    }
}
