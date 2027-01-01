use pank::tools;
use std::{env, fs, path, process};

async fn call(name: &str, arguments: serde_json::Value) -> Result<String, tools::Error> {
    let input = arguments.to_string();
    tools::execute(name, &input).await
}

async fn shell(command: &str) -> serde_json::Value {
    let output = call("bash", serde_json::json!({"command":command}))
        .await
        .expect("shell");
    serde_json::from_str(&output).expect("shell result")
}

async fn files() {
    let written = call(
        "write",
        serde_json::json!({"path":"message","content":"hello \u{3bb}"}),
    )
    .await
    .expect("write");
    assert!(written.contains("8 bytes"));
    let read = call("read", serde_json::json!({"path":"message"}))
        .await
        .expect("read");
    assert_eq!(read, "hello \u{3bb}");
    call("write", serde_json::json!({"path":"message","content":"x"}))
        .await
        .expect("overwrite");
    assert_eq!(
        call("read", serde_json::json!({"path":"message"}))
            .await
            .expect("short read"),
        "x"
    );
    let content = "x".repeat(0x0010_0001);
    call("write", serde_json::json!({"path":"big","content":content}))
        .await
        .expect("large write");
    let saved = fs::read_to_string("big").expect("read large write");
    assert_eq!(saved, content);
    call("read", serde_json::json!({"path":"missing"}))
        .await
        .expect_err("missing file");
    call(
        "write",
        serde_json::json!({"path":"missing/parent","content":"x"}),
    )
    .await
    .expect_err("missing parent");
}

async fn paths() {
    let home = env::var_os("HOME").expect("fixture home");
    let prompt = path::PathBuf::from(home).join("prompt.txt");
    call(
        "write",
        serde_json::json!({"path":prompt,"content":"draft"}),
    )
    .await
    .expect("absolute path");
    std::os::unix::fs::symlink(&prompt, "prompt-link").expect("symlink");
    call(
        "write",
        serde_json::json!({"path":"prompt-link","content":"changed"}),
    )
    .await
    .expect("write through symlink");
    for value in ["../home/prompt.txt", "./prompt-link"] {
        let text = call("read", serde_json::json!({"path":value}))
            .await
            .expect("read");
        assert_eq!(text, "changed");
    }
    let large = format!("{}!", "x".repeat(0x0001_0000));
    fs::write("large", large).expect("large fixture");
    let first = call("read", serde_json::json!({"path":"large"}))
        .await
        .expect("first page");
    let (body, after) = first.rsplit_once("after: ").expect("continuation cursor");
    assert!(body.contains("large:1: xxx"));
    assert!(!body.contains('!'));
    assert!(first.len() <= 0x0001_0000);
    let last = call("read", serde_json::json!({"path":"large","after":after}))
        .await
        .expect("continued page");
    assert!(last.ends_with("!\nafter: 1"));
    call("read", serde_json::json!({"path":"message","extra":true}))
        .await
        .expect_err("unknown field");
    tools::execute("unknown", "{}")
        .await
        .expect_err("unknown tool");
    tools::execute("read", "not json")
        .await
        .expect_err("invalid JSON");
}

async fn commands() {
    let reply = shell("printf output; printf error >&2; exit 7").await;
    assert_eq!(reply.get("stdout"), Some(&serde_json::json!("output")));
    assert_eq!(reply.get("stderr"), Some(&serde_json::json!("error")));
    assert_eq!(
        reply.get("status").and_then(serde_json::Value::as_i64),
        Some(7)
    );
    let environment = shell(r#"printf %s "$PANK_FIXTURE_VALUE""#).await;
    assert_eq!(
        environment.get("stdout"),
        Some(&serde_json::json!("inherited"))
    );
    let written = shell("printf shell-file > from-shell; cat from-shell").await;
    assert_eq!(
        written.get("stdout"),
        Some(&serde_json::json!("shell-file"))
    );
    let unicode = shell("printf '\\377'").await;
    assert_eq!(unicode.get("stdout"), Some(&serde_json::json!("\u{fffd}")));
    let cwd = shell("pwd").await;
    let expected = format!("{}\n", env::current_dir().expect("cwd").display());
    assert_eq!(cwd.get("stdout"), Some(&serde_json::json!(expected)));
    let outside = shell(r#"cat "$HOME/prompt.txt""#).await;
    assert_eq!(outside.get("stdout"), Some(&serde_json::json!("changed")));
    assert!(matches!(call("bash", serde_json::json!({"command":"while :; do printf xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx; done"})).await, Err(tools::Error::Shell(pank::shell::Error::Output(_)))));
}

async fn cancellation() {
    let task = tokio::spawn(async {
        call("bash", serde_json::json!({"command":"(sleep 2; printf escaped > escaped) & printf ready > ready; wait"})).await
    });
    let deadline = std::time::Duration::from_secs(60);
    tokio::time::timeout(deadline, async {
        while !path::Path::new("ready").exists() {
            let interval = std::time::Duration::from_millis(10);
            tokio::time::sleep(interval).await;
        }
    })
    .await
    .expect("child ready");
    task.abort();
    assert!(task.await.expect_err("cancelled task").is_cancelled());
    let delay = std::time::Duration::from_secs(3);
    tokio::time::sleep(delay).await;
    assert!(!path::Path::new("escaped").exists());
}

#[tokio::test]
async fn tools_contract() {
    if env::var_os("PANK_TOOLS_FIXTURE").is_some() {
        let binary = std::path::Path::new(env!("CARGO_BIN_EXE_pank"));
        pank::runtime::initialize(binary);
        let registry = tools::registry(None).await.expect("registry");
        let mut names: Vec<_> = registry
            .definitions
            .as_array()
            .expect("definitions")
            .iter()
            .map(|tool| {
                tool.get("name")
                    .and_then(serde_json::Value::as_str)
                    .expect("tool name")
            })
            .collect();
        names.sort_unstable();
        assert_eq!(
            names,
            [
                "background_input",
                "background_list",
                "background_start",
                "background_status",
                "background_stop",
                "bash",
                "codemode",
                "context_refresh",
                "context_status",
                "debug_errors",
                "debug_ui",
                "edit",
                "edit_ast",
                "edit_hashline",
                "edit_patch",
                "find",
                "grep",
                "read",
                "sessions_list",
                "sessions_read",
                "sessions_search",
                "ui_control",
                "write",
            ]
        );
        files().await;
        edits().await;
        code().await;
        paths().await;
        commands().await;
        cancellation().await;
        return;
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let root = env::temp_dir().join(format!("pank-tools-{}-{stamp}", process::id()));
    let project = root.join("project");
    let home = root.join("home");
    fs::create_dir_all(&project).expect("project fixture");
    fs::create_dir_all(&home).expect("home fixture");
    let executable = env::current_exe().expect("test executable");
    let status = tokio::process::Command::new(executable)
        .args(["--exact", "tools_contract", "--nocapture"])
        .current_dir(&project)
        .env("HOME", &home)
        .env("PANK_TOOLS_FIXTURE", "1")
        .env("PANK_FIXTURE_VALUE", "inherited")
        .status()
        .await
        .expect("fixture process");
    fs::remove_dir_all(&root).expect("remove fixtures");
    assert!(status.success());
}

async fn edits() {
    use std::os::unix::fs::PermissionsExt as _;
    let original = "aaa\r\nhello \u{3bb}\r\nend";
    fs::write("source", original).expect("source");
    let mode = fs::Permissions::from_mode(0o750);
    fs::set_permissions("source", mode).expect("mode");
    for (edits, reason) in [
        (serde_json::json!([{"old":"aa","new":"b"}]), "multiple"),
        (
            serde_json::json!([{"old":"end","new":"ok"},{"old":"missing","new":"no"}]),
            "did not match",
        ),
        (
            serde_json::json!([{"old":"hello","new":"hi"},{"old":"ello","new":""}]),
            "overlap",
        ),
        (serde_json::json!([{"old":"","new":"hi"}]), "nonempty"),
    ] {
        let input = serde_json::json!({"path":"source","edits":edits});
        let error = call("edit", input).await.expect_err("must reject");
        assert!(error.to_string().contains(reason));
        assert_eq!(fs::read_to_string("source").expect("unchanged"), original);
    }
    let input = serde_json::json!({"path":"source","edits":[{"old":"end","new":""},{"old":"hello","new":"end"}]});
    call("edit", input).await.expect("apply");
    assert_eq!(
        fs::read_to_string("source").expect("result"),
        "aaa\r\nend \u{3bb}\r\n"
    );
    let permissions = fs::metadata("source").expect("metadata").permissions();
    assert_eq!(permissions.mode() & 0o777, 0o750);
}

async fn code() {
    fs::write("left", "first unused").expect("left");
    fs::write("right", "second").expect("right");
    let source = r#"const [a,b,c] = files; return b ? "unexpected" : c + ":" + a.slice(0,5)"#;
    let args = serde_json::json!({"paths":["left","absent","right"],"source":source});
    let result = call("codemode", args).await.expect("filter");
    assert!(result.starts_with("File 2:"));
    assert!(result.ends_with("second:first"));
    assert!(!result.contains("unused"));
    let invalid = serde_json::json!({"paths":[],"source":"return 7", "language":"scheme"});
    call("codemode", invalid)
        .await
        .expect_err("unsupported language");
}
