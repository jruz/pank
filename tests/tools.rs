use pank::tools;
use std::{env, fs, path, process};

async fn call(name: &str, arguments: serde_json::Value) -> Result<String, tools::Error> {
    let input = arguments.to_string();
    tools::execute(name, &input).await
}

async fn shell(command: &str) -> serde_json::Value {
    let output = call("shell", serde_json::json!({"command":command}))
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
    assert!(matches!(
        call(
            "write",
            serde_json::json!({"path":"oversized","content":"x".repeat(0x0010_0001)})
        )
        .await,
        Err(tools::Error::WriteLimit)
    ));
    assert!(!path::Path::new("oversized").exists());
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
    let prompt = path::PathBuf::from(home).join("prompt.scm");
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
    for value in ["../home/prompt.scm", "./prompt-link"] {
        let text = call("read", serde_json::json!({"path":value}))
            .await
            .expect("read");
        assert_eq!(text, "changed");
    }
    fs::write("large", vec![b'x'; 0x0001_0001]).expect("large fixture");
    assert!(matches!(
        call("read", serde_json::json!({"path":"large"})).await,
        Err(tools::Error::OutputLimit)
    ));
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
    let outside = shell(r#"cat "$HOME/prompt.scm""#).await;
    assert_eq!(outside.get("stdout"), Some(&serde_json::json!("changed")));
    assert!(matches!(call("shell", serde_json::json!({"command":"while :; do printf xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx; done"})).await, Err(tools::Error::OutputLimit)));
}

async fn cancellation() {
    let task = tokio::spawn(async {
        call("shell", serde_json::json!({"command":"(sleep 2; printf escaped > escaped) & printf ready > ready; wait"})).await
    });
    let delay = std::time::Duration::from_secs(3);
    tokio::time::timeout(delay, async {
        while !path::Path::new("ready").exists() {
            let interval = std::time::Duration::from_millis(10);
            tokio::time::sleep(interval).await;
        }
    })
    .await
    .expect("child ready");
    task.abort();
    assert!(task.await.expect_err("cancelled task").is_cancelled());
    tokio::time::sleep(delay).await;
    assert!(!path::Path::new("escaped").exists());
}

#[tokio::test]
async fn tools_contract() {
    if env::var_os("PANK_TOOLS_FIXTURE").is_some() {
        assert_eq!(
            tools::definitions().as_array().expect("definitions").len(),
            4
        );
        files().await;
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
