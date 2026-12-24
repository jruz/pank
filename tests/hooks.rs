use pank::{hooks, modules::Extension};

#[tokio::test]
async fn handlers_reload_and_fail_closed() {
    let file = std::env::temp_dir().join(format!("pank-hook-{}.scm", std::process::id()));
    let path = file.as_path();
    let source = Some(path);
    let invoke = || hooks::policy(source, Extension::Tools, "handle-tool", &["read", "{}"]);
    assert_eq!(invoke().await.expect("embedded handler"), None);
    tokio::fs::write(
        &file,
        "(define (handle-tool name args) (string-append name args))",
    )
    .await
    .expect("replace");
    assert_eq!(invoke().await.expect("override").as_deref(), Some("read{}"));
    tokio::fs::write(&file, "(define (handle-tool name args) 42)")
        .await
        .expect("invalid");
    invoke()
        .await
        .expect_err("invalid return must not delegate");
    tokio::fs::write(
        &file,
        "(define (handle-tool name args) (handle-tool name args))",
    )
    .await
    .expect("loop");
    assert_eq!(invoke().await, Err("extension timed out"));
    tokio::fs::remove_file(&file).await.expect("cleanup");
}
