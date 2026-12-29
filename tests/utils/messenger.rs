use serde_json::json;
use tokio::{io::AsyncWriteExt as _, net};

fn field(text: &str, name: &str) -> String {
    text.lines()
        .find_map(|line| line.strip_prefix(name))
        .expect("message field")
        .to_owned()
}

fn answer(text: &str, message: &str) -> serde_json::Value {
    json!({
        "action":"reply",
        "to":field(text, "from: "),
        "replyTo":field(text, "message-id: "),
        "message":message
    })
}

fn command(text: &str) -> serde_json::Value {
    let mut words = text.splitn(4, ' ').skip(1);
    json!({
        "action":"send",
        "to":words.next().expect("recipient"),
        "priority":words.next().expect("priority"),
        "message":words.next().expect("message")
    })
}

fn argument(arguments: &serde_json::Value, name: &str) -> String {
    let value = arguments.get(name).and_then(serde_json::Value::as_str);
    value.expect("argument").to_owned()
}

async fn request(mut socket: net::TcpStream, id: usize, arguments: &serde_json::Value) {
    let call = json!({
        "type":"function_call",
        "name":"messenger",
        "call_id":format!("messenger-{id}"),
        "arguments":arguments.to_string()
    });
    let completed = json!({"type":"response.completed","response":{"output":[call]}});
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {completed}\n\n"
    );
    let bytes = response.as_bytes();
    socket.write_all(bytes).await.expect("messenger call");
}

pub fn latest(body: &serde_json::Value) -> String {
    let items = body.get("input").and_then(serde_json::Value::as_array);
    let item = items.expect("input").last().expect("latest item");
    let text = item.get("content").or_else(|| item.get("output"));
    let content = text.and_then(serde_json::Value::as_str);
    content.expect("text").to_owned()
}

fn verify_single(body: &serde_json::Value, text: &str) {
    let id = field(text, "message-id: ");
    let input = body.get("input").expect("input").to_string();
    assert_eq!(input.matches(&id).count(), 1, "{input}");
}

async fn pause(socket: net::TcpStream, text: &str) {
    if text == "hold" {
        super::wait_for_terminal("messenger-hold").await;
        return;
    }
    if text == "hold late" {
        super::wait_for_terminal("messenger-late").await;
        return;
    }
    assert_eq!(text, "wait");
    super::wait_for_terminal("messenger-wait").await;
    super::respond(socket, "waited").await;
}

pub async fn fixture(server: &net::TcpListener) {
    let mut draft = String::new();
    for id in 0.. {
        let (socket, body, _) = super::capture(server).await;
        let text = latest(&body);
        if text.starts_with("send ") {
            let arguments = command(&text);
            draft = argument(&arguments, "message");
            request(socket, id, &arguments).await;
        } else if text.starts_with("Message NOT sent.") {
            assert!(text.contains("also check errors"), "{text}");
            assert!(!text.contains("run the tests"), "{text}");
            let arguments = answer(&text, "revised report");
            draft = argument(&arguments, "message");
            request(socket, id, &arguments).await;
        } else if text.starts_with("Queued ") {
            super::respond(socket, &format!("queued: {draft}")).await;
        } else if text.contains("is offline") {
            super::respond(socket, "peer is offline").await;
        } else if text.contains("reply-to: ") {
            assert!(text.contains("revised report"), "{text}");
            super::respond(socket, "peer answered").await;
        } else if text.contains("run the tests") {
            assert!(text.contains("not from your user"), "{text}");
            super::wait_for_terminal("messenger-draft").await;
            let arguments = answer(&text, "first draft");
            request(socket, id, &arguments).await;
        } else if text.contains("priority: urgent") {
            verify_single(&body, &text);
            let content = text.lines().last().expect("content");
            super::respond(socket, &format!("urgent received: {content}")).await;
        } else {
            pause(socket, &text).await;
        }
    }
}
