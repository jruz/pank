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
    let sample = Conversation {
        history: vec![json!({"role":"user","content":"pagination probe"})],
        ..Conversation::default()
    };
    for number in 1_u8..=21 {
        let id = format!("page-{number:02}");
        sessions::create(&root, "pagination", &id, &sample)
            .await
            .expect("pagination fixture");
    }
    for id in ["foreign", "forest"] {
        sessions::create(&root, "another-project", id, &secret)
            .await
            .expect("foreign session");
    }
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
    query(server, socket, "sessions_read", arguments).await
}

async fn query(
    server: &net::TcpListener,
    socket: net::TcpStream,
    name: &str,
    arguments: &Value,
) -> (net::TcpStream, String) {
    super::exa::call(socket, 0, name, arguments).await;
    let (next, body, _) = super::capture(server).await;
    (next, super::messenger::latest(&body))
}

async fn opened(server: &net::TcpListener, id: &str) -> (net::TcpStream, String) {
    let (socket, body, _) = super::capture(server).await;
    let input = body.get("input").and_then(Value::as_array).expect("input");
    assert_eq!(input.len(), 1, "{input:?}");
    let prompt = super::messenger::latest(&body);
    assert!(prompt.contains(id), "{prompt}");
    assert!(!prompt.contains("fixture-stage"), "{prompt}");
    if prompt.ends_with("headless prompt") {
        assert!(prompt.contains("sessions_read"));
    } else {
        assert!(
            prompt.contains("## Conversation \u{b7} Page -1"),
            "{prompt}"
        );
        assert!(prompt.contains("second answered"), "{prompt}");
        assert!(!prompt.contains("beta answered"), "{prompt}");
    }
    (socket, prompt)
}

async fn pagination(server: &net::TcpListener, mut socket: net::TcpStream) -> net::TcpStream {
    let listing = [
        json!({"path":"pagination"}),
        json!({"path":"pagination","offset":20_u8}),
        json!({"path":"pagination","limit":0_u8}),
    ];
    let searching = [
        json!({"path":"pagination","query":"pagination probe"}),
        json!({"path":"pagination","query":"pagination probe","offset":20_u8}),
        json!({"path":"pagination","query":"pagination probe","limit":0_u8}),
    ];
    for (tool, [defaults, remaining, unlimited]) in
        [("sessions_list", listing), ("sessions_search", searching)]
    {
        let (first, page) = query(server, socket, tool, &defaults).await;
        assert_eq!(page.matches("pagination probe").count(), 20, "{page}");
        let (next, last) = query(server, first, tool, &remaining).await;
        assert_eq!(last.matches("pagination probe").count(), 1, "{last}");
        let (done, all) = query(server, next, tool, &unlimited).await;
        assert_eq!(all, format!("{page}\n\n{last}"));
        socket = done;
    }
    socket
}

async fn catalog(server: &net::TcpListener, socket: net::TcpStream, id: &str) -> net::TcpStream {
    let (socket, local) = query(server, socket, "sessions_list", &json!({})).await;
    assert!(
        local.contains(id) && local.contains("alpha prompt"),
        "{local}"
    );
    assert!(
        local.contains("(current)") && local.contains("2 turns"),
        "{local}"
    );
    assert!(
        !local.contains("another-project") && !local.contains("pagination probe"),
        "{local}"
    );
    let (socket, all_projects) = query(
        server,
        socket,
        "sessions_list",
        &json!({"all":true,"limit":0_u8}),
    )
    .await;
    assert!(
        all_projects.contains("another-project") && all_projects.contains(id),
        "{all_projects}"
    );
    let search = "sessions_search";
    let (socket, tools) = query(server, socket, search, &json!({"query":"fixture-stage"})).await;
    assert_eq!(tools, "No results.");
    let args = json!({"query":"foreign secret"});
    let (socket, matches) = query(server, socket, search, &args).await;
    assert_eq!(matches, "No results.");
    let page = |limit: u8, offset: u8| json!({"query":"foreign secret","all":true,"limit":limit,"offset":offset});
    let unlimited = page(0, 0);
    let (socket, all) = query(server, socket, search, &unlimited).await;
    assert!(
        all.contains("another-project") && all.contains("Turn 1"),
        "{all}"
    );
    assert!(all.contains("foreign") && all.contains("forest"), "{all}");
    let start = page(1, 0);
    let (socket, first) = query(server, socket, search, &start).await;
    let next = page(1, 1);
    let (socket, second) = query(server, socket, search, &next).await;
    assert_eq!(all, format!("{first}\n\n{second}"));
    let ambiguous = json!({"path":"another-project","id":"fore"});
    let (socket, error) = read(server, socket, &ambiguous).await;
    assert!(
        error.contains("Ambiguous") && !error.contains("secret"),
        "{error}"
    );
    let selected = json!({"path":"another-project","id":"forei","turn":1_u8});
    let (socket, text) = read(server, socket, &selected).await;
    assert!(
        text.contains("Session foreign, turn 1") && text.contains("foreign secret"),
        "{text}"
    );
    socket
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
    let socket = catalog(server, socket, id).await;
    let socket = pagination(server, socket).await;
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
    answer(server, "beta answered").await;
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
