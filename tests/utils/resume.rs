use pank::sessions;
use serde_json::{Value, json};
use tokio::{net, process};

async fn answer(server: &net::TcpListener, text: &str) -> Vec<Value> {
    let (socket, body, _) = super::capture(server).await;
    super::respond(socket, text).await;
    body.get("input")
        .and_then(Value::as_array)
        .expect("input")
        .clone()
}

fn referenced(input: &[Value], earlier: &str, prompt: &str) {
    let [reference, current] = <&[Value; 2]>::try_from(input).expect("reference and message");
    let text = reference
        .get("content")
        .and_then(Value::as_str)
        .expect("reference");
    assert!(text.contains("## Conversation"));
    assert!(text.contains(earlier));
    assert!(!text.contains("beta prompt"));
    assert_eq!(current, &json!({"role":"user","content":prompt}));
}

pub async fn fixture(server: &net::TcpListener) {
    answer(server, "alpha answered").await;
    let second = answer(server, "beta answered").await;
    assert_eq!(second, [json!({"role":"user","content":"beta prompt"})]);
    let picked = answer(server, "picked answered").await;
    referenced(&picked, "alpha answered", "picked prompt");
    let next = answer(server, "followup answered").await;
    assert!(next.starts_with(&picked));
    assert_eq!(next.len(), 4);
    let reopened = answer(server, "reopened answered").await;
    referenced(&reopened, "followup answered", "reopened prompt");
    let direct = answer(server, "direct answered").await;
    referenced(&direct, "reopened answered", "direct prompt");
}

pub async fn restarts(child: &mut process::Command, port: u16) {
    child.arg("--resume");
    assert!(child.status().await.expect("picker").success());
    let home = std::env::var_os("PANK_TEST_HOME").expect("fixture home");
    let root = std::path::PathBuf::from(home).join(".config/pank/sessions");
    let project = format!("fixture-{port}");
    let saved = sessions::entries(&root, &project).await.expect("sessions");
    let latest = saved.first().expect("latest session");
    child.arg(&latest.id);
    assert!(child.status().await.expect("direct").success());
}
