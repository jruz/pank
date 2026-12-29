use pank::context::Conversation;
use serde_json::json;
use tokio::{io::AsyncWriteExt as _, net};

const CALLS: usize = 3000;

pub fn seed(saved: &mut Conversation) {
    for index in 0..CALLS {
        let id = format!("old-{index}");
        let arguments = json!({"command":format!("printf old-{index}")}).to_string();
        let call = json!({"type":"function_call","name":"bash","call_id":id,"arguments":arguments});
        let output = json!({"status":0_u8,"stdout":format!("old-{index}"),"stderr":""}).to_string();
        let result = json!({"type":"function_call_output","call_id":id,"output":output});
        saved.history.extend([call, result]);
    }
}

fn call(name: &str, id: &str, arguments: &serde_json::Value) -> serde_json::Value {
    let text = arguments.to_string();
    json!({"type":"function_call","name":name,"call_id":id,"arguments":text})
}

async fn request(socket: &mut net::TcpStream, calls: &[serde_json::Value]) {
    let completed = json!({"type":"response.completed","response":{"output":calls}});
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {completed}\n\n"
    );
    let bytes = response.as_bytes();
    socket.write_all(bytes).await.expect("tool calls");
}

fn shared(prefix: &str) -> [serde_json::Value; 3] {
    let source = "(define (run text) text)";
    let commands = ["true", "exit 3"];
    let batch = json!({"commands":commands.map(|command|json!({"command":command}))});
    let script = json!({"paths":["example.txt"],"source":source});
    let shell = json!({"command":"printf shared"});
    [
        call("background_start", &format!("{prefix}-batch"), &batch),
        call("codemode", &format!("{prefix}-script"), &script),
        call("bash", &format!("{prefix}-shell"), &shell),
    ]
}

pub async fn fixture(server: &net::TcpListener) {
    let (mut parent, _, _) = super::capture(server).await;
    let spawn = json!({"role":"builder","phase":1_u8});
    let commands = [
        "until test -f ../fail-job; do sleep 0.05; done; exit 1",
        "until test -f ../pass-job; do sleep 0.05; done",
    ];
    let batch = json!({"commands":commands.map(|command|json!({"command":command}))});
    let source = "(define (run text) (let loop () (loop)))";
    let script = json!({"paths":["example.txt"],"source":source});
    let mut calls = shared("main").to_vec();
    calls.extend([
        call("subagents_spawn", "mirror", &spawn),
        call("background_start", "live-batch", &batch),
        call("codemode", "live-script", &script),
    ]);
    request(&mut parent, &calls).await;
    let mut workers = Vec::new();
    let (mut worker, _, _) = super::capture(server).await;
    super::wait_for_terminal("main-tools-visible").await;
    let tools = shared("worker");
    request(&mut worker, &tools).await;
    let (answered, body, _) = super::capture_parent(server, &mut workers).await;
    let history = body.get("input").expect("history").to_string();
    assert!(history.contains("fixture-stage"));
    super::respond(answered, "all launched").await;
    let pending = match workers.pop() {
        Some(socket) => socket,
        None => super::capture(server).await.0,
    };
    super::wait_for_terminal("worker-reply").await;
    super::respond(pending, "mirrored").await;
    let (reviewed, _, _) = super::capture(server).await;
    super::respond(reviewed, "all reviewed").await;
    let (mut waiting, _, _) = super::capture(server).await;
    let command = "while ! test -f ../late-job; do sleep 0.05; done; printf late-output; exit 7";
    let start = json!({"commands":[{"command":command}]});
    let late = call("background_start", "late-job", &start);
    let quick = json!({"command":"printf newer"});
    let newer = call("bash", "newer-shell", &quick);
    request(&mut waiting, &[late, newer]).await;
    let (started, _, _) = super::capture(server).await;
    super::respond(started, "job started").await;
    let (wake, report, _) = super::capture(server).await;
    let text = report.to_string();
    assert_eq!(text.matches("Exited (7)").count(), 1);
    assert!(text.contains("\\nlate-output"));
    super::respond(wake, "handled late failure").await;
}
