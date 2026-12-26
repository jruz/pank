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

fn continued(earlier: &[Value], reply: &str, prompt: &str) -> Vec<Value> {
    let latest = [
        json!({"role":"assistant","content":reply}),
        json!({"role":"user","content":prompt}),
    ];
    [earlier, &latest].concat()
}

pub async fn fixture(server: &net::TcpListener) {
    let first = answer(server, "alpha answered").await;
    let second = answer(server, "beta answered").await;
    assert_eq!(second, [json!({"role":"user","content":"beta prompt"})]);
    let picked = answer(server, "picked answered").await;
    assert_eq!(picked, continued(&first, "alpha answered", "picked prompt"));
    let reopened = answer(server, "reopened answered").await;
    assert_eq!(
        reopened,
        continued(&picked, "picked answered", "reopened prompt")
    );
    let direct = answer(server, "direct answered").await;
    assert_eq!(
        direct,
        continued(&reopened, "reopened answered", "direct prompt")
    );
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
