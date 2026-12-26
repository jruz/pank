use pank::{context::Conversation, sessions};
use serde_json::{Value, json};
use std::path::PathBuf;
use tokio::{net, process};

const REPLY: &str = "alpha answered with a reply that is long enough to need several small pages";

fn root() -> PathBuf {
    let home = std::env::var_os("PANK_TEST_HOME").expect("fixture home");
    PathBuf::from(home).join(".config/pank/sessions")
}

fn port(server: &net::TcpListener) -> u16 {
    server.local_addr().expect("address").port()
}

async fn foreign() {
    let secret = Conversation {
        history: vec![json!({"role":"user","content":"foreign secret"})],
        ..Conversation::default()
    };
    let root = root();
    sessions::create(&root, "another-project", "foreign", &secret)
        .await
        .expect("foreign session");
}

async fn original(port: u16) -> (String, Vec<Value>) {
    let project = format!("fixture-{port}");
    let root = root();
    let saved = sessions::entries(&root, &project).await.expect("entries");
    let expected = json!("alpha prompt");
    let mut found = Vec::new();
    for entry in saved {
        let conversation = sessions::load(&root, &project, &entry.id)
            .await
            .expect("session");
        let first = conversation
            .history
            .first()
            .and_then(|item| item.get("content"));
        if first == Some(&expected) {
            found.push((entry.id, conversation.history));
        }
    }
    let [session] = <[_; 1]>::try_from(found).expect("one original session");
    session
}

async fn answer(server: &net::TcpListener, text: &str) {
    let (socket, _, _) = super::capture(server).await;
    super::respond(socket, text).await;
}

async fn read(
    server: &net::TcpListener,
    socket: net::TcpStream,
    arguments: &Value,
) -> (net::TcpStream, String) {
    super::exa::call(socket, 0, "read_session", arguments).await;
    let (next, body, _) = super::capture(server).await;
    (next, super::messenger::latest(&body))
}

async fn opened(server: &net::TcpListener, id: &str) -> (net::TcpStream, String) {
    let (socket, body, _) = super::capture(server).await;
    let input = body.get("input").and_then(Value::as_array).expect("input");
    assert_eq!(input.len(), 1, "{input:?}");
    let serialized = body.to_string();
    for prior in ["alpha prompt", "alpha answered", "fixture-stage"] {
        assert!(!serialized.contains(prior), "{serialized}");
    }
    let prompt = super::messenger::latest(&body);
    assert!(
        prompt.contains(id) && prompt.contains("read_session"),
        "{prompt}"
    );
    (socket, prompt)
}

async fn picked(server: &net::TcpListener, id: &str) {
    let (socket, _) = opened(server, id).await;
    let (socket, text) = read(server, socket, &json!({"id":id})).await;
    assert_eq!(
        text,
        format!(
            "Session {id}, page 1 of 1\n\n[Turn 1] User:\nalpha prompt\n\n[Turn 1] Assistant:\n{REPLY}\n\n[Turn 2] User:\nsecond prompt\n\n[Turn 2] Assistant:\nsecond answered"
        )
    );
    let (socket, details) = read(server, socket, &json!({"id":id,"turn":1_u8,"tools":true})).await;
    assert!(
        details.contains("[Turn 1] Tool call read (exa-0):\n{\"path\":\"example.txt\"}"),
        "{details}"
    );
    assert!(
        details.contains("[Turn 1] Tool result (exa-0) success:\nfixture-stage"),
        "{details}"
    );
    assert!(!details.contains("second prompt"), "{details}");
    let (socket, missing) = read(server, socket, &json!({"id":id,"turn":3_u8})).await;
    assert!(
        missing.ends_with("No turn 3; the last turn is 2"),
        "{missing}"
    );
    let (socket, other) = read(server, socket, &json!({"id":"foreign"})).await;
    assert_eq!(other, "Tool failed: No session foreign in this project");
    let (socket, escaped) = read(server, socket, &json!({"id":"../another-project/foreign"})).await;
    assert_eq!(escaped, "Tool failed: Invalid session id");
    let (socket, empty) = read(server, socket, &json!({"id":""})).await;
    assert_eq!(empty, "Tool failed: Invalid session id");
    super::respond(socket, "picked referenced").await;
}

async fn paged(server: &net::TcpListener, id: &str) {
    let (mut socket, _) = opened(server, id).await;
    let mut reply = String::new();
    let mut page = 1_usize;
    loop {
        let (next, text) = read(server, socket, &json!({"id":id,"page":page})).await;
        socket = next;
        let (_, content) = text.split_once("\n\n").expect("header");
        let (body, rest) = content
            .split_once("\n\nMore follows.")
            .map_or((content, None), |(body, rest)| (body, Some(rest)));
        let (label, part) = body.split_once(":\n").expect("label");
        if label.starts_with("[Turn 1] Assistant") {
            assert_eq!(label.ends_with(" (continued)"), !reply.is_empty());
            reply.push_str(part);
        }
        page += 1;
        let Some(hint) = rest else {
            break;
        };
        assert!(hint.ends_with(&format!("page {page}.")), "{hint}");
    }
    assert_eq!(reply, REPLY);
    let (last, beyond) = read(server, socket, &json!({"id":id,"page":page})).await;
    let expected = format!("No page {page}; the last page is {}", page - 1);
    assert!(beyond.ends_with(&expected), "{beyond}");
    super::respond(last, "direct referenced").await;
}

pub async fn fixture(server: &net::TcpListener) {
    foreign().await;
    let (asked, _, _) = super::capture(server).await;
    super::exa::call(asked, 0, "read", &json!({"path":"example.txt"})).await;
    answer(server, REPLY).await;
    answer(server, "second answered").await;
    super::wait_for_terminal("alpha-saved").await;
    let port = port(server);
    let (id, history) = original(port).await;
    picked(server, &id).await;
    paged(server, &id).await;
    for reply in ["reopened referenced", "started referenced"] {
        let (socket, _) = opened(server, &id).await;
        super::respond(socket, reply).await;
    }
    let (headless, prompt) = opened(server, &id).await;
    assert!(prompt.ends_with("\n\nheadless prompt"), "{prompt}");
    super::respond(headless, "headless referenced").await;
    assert_eq!(original(port).await, (id, history));
}

pub async fn restarts(child: &mut process::Command, port: u16) {
    child.arg("--reference");
    assert!(child.status().await.expect("picker").success());
    let (id, _) = original(port).await;
    child.arg(&id);
    assert!(child.status().await.expect("direct").success());
    child.args(["--print", "headless prompt"]);
    assert!(child.status().await.expect("headless").success());
}
