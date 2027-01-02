use pank::sessions;
use serde_json::{Value, json};
use tokio::{net, process};

async fn answer(server: &net::TcpListener, text: &str) -> Vec<Value> {
    let (socket, body, _) = super::capture(server).await;
    if text != "beta answered" {
        assert_eq!(body.get("model"), Some(&json!("gpt-6.1-sol")));
        assert_eq!(body.get("service_tier"), Some(&json!("priority")));
    }
    super::respond(socket, text).await;
    body.get("input")
        .and_then(Value::as_array)
        .expect("input")
        .clone()
}

fn continued(input: &[Value], earlier: &[Value], prompt: &str) {
    assert!(input.starts_with(earlier));
    assert_eq!(input.len(), earlier.len() + 2);
    let current = json!({"role":"user","content":prompt});
    assert_eq!(input.last(), Some(&current));
}

pub async fn fixture(server: &net::TcpListener) {
    let first = answer(server, "alpha answered").await;
    let second = answer(server, "beta answered").await;
    assert_eq!(second, [json!({"role":"user","content":"beta prompt"})]);
    let picked = answer(server, "picked answered").await;
    continued(&picked, &first, "picked prompt");
    let next = answer(server, "followup answered").await;
    continued(&next, &picked, "followup prompt");
    let reopened = answer(server, "reopened answered").await;
    continued(&reopened, &next, "reopened prompt");
    let direct = answer(server, "direct answered").await;
    continued(&direct, &reopened, "direct prompt");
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
