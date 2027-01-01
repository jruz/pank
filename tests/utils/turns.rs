use serde_json::{Value, json};
use tokio::net;

async fn answer(server: &net::TcpListener, text: &str) -> Vec<Value> {
    let (socket, body, _) = super::capture(server).await;
    super::respond(socket, text).await;
    body.get("input")
        .and_then(Value::as_array)
        .expect("input")
        .clone()
}

pub async fn fixture(server: &net::TcpListener) {
    let (socket, _, _) = super::capture(server).await;
    let arguments = json!({"path":"example.txt"});
    super::exa::call(socket, 1, "read", &arguments).await;
    let archived = answer(server, "first answered").await;
    let stored = json!(archived).to_string();
    assert!(stored.contains("fixture-stage"), "{stored}");
    let complete = answer(server, "second answered").await;
    assert!(complete.starts_with(&archived));
    let current = complete.last().expect("second prompt");
    let omitted = answer(server, "third answered").await;
    assert_eq!(omitted.first(), Some(current));
    let restored = answer(server, "fourth answered").await;
    let source = restored.first().expect("reference");
    let reference = source.to_string();
    assert!(reference.contains("first answered"));
    assert!(reference.contains("third answered"));
    assert!(!reference.contains("fixture-stage"));
    let last = json!({"role":"user","content":"fourth prompt"});
    assert_eq!(restored.last(), Some(&last));
}
