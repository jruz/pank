use serde_json::{Value, json};
use tokio::{io::AsyncWriteExt as _, net};

const BUDGET: u32 = 400_000;

async fn call(mut socket: net::TcpStream, name: &str, arguments: &Value, tokens: u32) {
    let item = json!({"type":"function_call","name":name,"call_id":format!("{name}-{tokens}"),"arguments":arguments.to_string()});
    let completed = json!({"type":"response.completed","response":{"output":[item],"usage":{"input_tokens":tokens}}});
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {completed}\n\n"
    );
    let bytes = response.as_bytes();
    socket.write_all(bytes).await.expect("call");
}

fn input(body: &Value) -> &Vec<Value> {
    body.get("input").and_then(Value::as_array).expect("input")
}

pub fn session(pointer: &str) -> &str {
    pointer
        .lines()
        .find_map(|line| line.strip_prefix("Session "))
        .expect("session ID")
}

async fn handed_off(server: &net::TcpListener, messages: &[&str]) -> (net::TcpStream, String) {
    let (socket, body, _) = super::capture(server).await;
    let worker = messages.contains(&super::BUILD);
    let (pointer, restored, role) = if worker {
        let (resume, instructions) = input(&body).split_last().expect("worker context");
        (resume, instructions, "developer")
    } else {
        let (page, steering) = input(&body).split_first().expect("restored context");
        (page, steering, "user")
    };
    let kept: Vec<_> = messages
        .iter()
        .map(|text| json!({"role":"user","content":text}))
        .collect();
    assert_eq!(restored, kept, "{body}");
    assert_eq!(pointer.get("role"), Some(&json!(role)));
    let offered = body.get("tools").expect("tools").to_string();
    if worker {
        assert!(
            !offered.contains("sessions_") && !offered.contains("subagents_"),
            "{offered}"
        );
        assert!(offered.contains("read"));
    } else {
        assert!(offered.contains("sessions_read"), "{offered}");
    }
    (
        socket,
        pointer
            .get("content")
            .expect("content")
            .as_str()
            .expect("projection")
            .to_owned(),
    )
}

async fn recalled(
    server: &net::TcpListener,
    socket: net::TcpStream,
    pointer: &str,
    expected: &str,
) -> net::TcpStream {
    let arguments = json!({"id":session(pointer)});
    call(socket, "sessions_read", &arguments, 100).await;
    let (next, body, _) = super::capture(server).await;
    let text = super::messenger::latest(&body);
    assert!(text.contains(expected), "{text}");
    assert_eq!(input(&body).len(), 4, "{body}");
    next
}

async fn spawned(server: &net::TcpListener) -> (net::TcpStream, net::TcpStream) {
    let (first, body, _) = super::capture(server).await;
    let (second, _, _) = super::capture(server).await;
    if input(&body).len() == 1 {
        return (second, first);
    }
    (first, second)
}

async fn main_agent(server: &net::TcpListener, parent: net::TcpStream) -> String {
    let example = json!({"path":"example.txt"});
    let home = std::env::var_os("PANK_TEST_HOME").expect("fixture home");
    let marker = std::path::PathBuf::from(home).join("main-requested");
    tokio::fs::write(marker, "")
        .await
        .expect("main request marker");
    super::wait_for_terminal("main-steered").await;
    call(parent, "read", &example, BUDGET).await;
    let (fresh, pointer) = handed_off(server, &["keep this steering"]).await;
    let row = pointer
        .lines()
        .find(|line| line.contains(" worker (running) in "))
        .expect("active child");
    assert!(row.ends_with(": ## Phase 1: Build"), "{row}");
    let id = row.split_whitespace().nth(1).expect("session").to_owned();
    let informed = recalled(server, fresh, &pointer, "first prompt").await;
    let steer = json!({"id":id,"message":"check the lights"});
    call(informed, "subagents_steer", &steer, 200).await;
    let (last, body, _) = super::capture(server).await;
    assert_eq!(
        super::messenger::latest(&body),
        format!("Message queued for subagent {id}.")
    );
    super::respond(last, "main continued").await;
    id
}

async fn subagent(server: &net::TcpListener, worker: net::TcpStream, child: &str) {
    let example = json!({"path":"example.txt"});
    call(worker, "read", &example, BUDGET).await;
    let (fresh, pointer) = handed_off(server, &[super::BUILD, "check the lights"]).await;
    assert!(pointer.contains(child), "{pointer}");
    super::respond(fresh, "stage inspected").await;
}

pub async fn fixture(server: &net::TcpListener) {
    let (socket, _, _) = super::capture(server).await;
    let spawn = json!({"role":"worker","phase":1_u8});
    call(socket, "subagents_spawn", &spawn, 100).await;
    let (parent, worker) = spawned(server).await;
    let child = main_agent(server, parent).await;
    super::wait_for_terminal("main-continued").await;
    subagent(server, worker, &child).await;
    let (report, body, _) = super::capture(server).await;
    let notice = super::messenger::latest(&body);
    assert_eq!(
        notice,
        format!("Subagent {child} (worker): stage inspected\nReport unverifiable.")
    );
    super::respond(report, "both continued").await;
    let (resumed, continued, _) = super::capture(server).await;
    let kept = json!({"role":"user","content":"keep this steering"});
    let working = input(&continued);
    assert_eq!(working.get(1), Some(&kept));
    assert!(
        working
            .iter()
            .any(|item| item.get("role") == Some(&json!("user"))
                && item.to_string().contains("## Conversation"))
    );
    assert_eq!(working.iter().filter(|item| **item == kept).count(), 1);
    let reported = json!({"role":"assistant","content":"both continued"});
    assert!(working.contains(&reported), "{continued}");
    super::respond(resumed, "resumed after handoff").await;
}
