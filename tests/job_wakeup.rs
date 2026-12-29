use pank::jobs;
use std::time::Duration;

#[tokio::test]
async fn model_only_completion_wakes_worker_without_ui_notice() {
    let binary = std::path::Path::new(env!("CARGO_BIN_EXE_pank"));
    pank::runtime::initialize(binary);
    let registry = jobs::Registry::default();
    let pid = std::process::id();
    let root = std::env::temp_dir().join(format!("pank-model-only-{pid}"));
    tokio::fs::create_dir(&root)
        .await
        .expect("fixture directory");
    let path = root.join("agent.gleam");
    let policy=include_str!("../extensions/src/agent.gleam").replace("command(route, args)",r#"d.Obj([d.Field("op",d.Str("launch")),d.Field("mode",args),d.Field("interval_ms",d.Num(5000)),d.Field("request",d.Parsed("{\"commands\":[{\"command\":\"sleep 1\"}]}"))])"#).replace("d.Str(feedback(data))",r#"d.Str("started")"#).replace("t.JobComplete(row, _) -> {",r#"t.JobComplete(_, "silent") -> d.Obj([d.Field("model",d.Str("worker report"))]) t.JobComplete(row, _) -> {"#).replace("d.Flag(mode != \"report\")",r#"d.Flag(mode == "silent")"#).replace("t.JobComplete(row, _) -> {",r#"t.JobComplete(_, "custom") -> d.Obj([]) t.JobComplete(row, _) -> {"#);
    tokio::fs::write(&path, policy).await.expect("policy");
    let policy_path = path.as_path();
    let file = Some(policy_path);
    let deadline = Duration::from_secs(60);
    let started = jobs::dispatch(&registry, file, "tool", "custom").await;
    assert_eq!(started, "started");
    let idle = jobs::wait_for_delivery(&registry);
    tokio::time::timeout(deadline, idle)
        .await
        .expect("custom job does not require delivery");
    assert_eq!(jobs::running(&registry).await, 1);
    let silent = jobs::dispatch(&registry, file, "tool", "silent").await;
    assert_eq!(silent, "started");
    let worker = async {
        tokio::select! {
            biased;
            notice = jobs::next_notice(&registry) => Some(notice.text),
            () = jobs::wait_for_delivery(&registry) => None,
        }
    };
    tokio::time::timeout(deadline, async {
        let waiting = tokio::select! {
            biased;
            () = jobs::wait_for_delivery(&registry) => false,
            () = std::future::ready(()) => true,
        };
        assert!(waiting, "silent job requires delivery");
        let notice = worker.await;
        assert_eq!(notice, None);
        jobs::shutdown(&registry).await.expect("job shutdown");
    })
    .await
    .expect("worker wakeup");
    tokio::fs::remove_dir_all(root).await.expect("cleanup");
    let (_, report) = jobs::pending(&registry).await.expect("model delivery");
    assert_eq!(report, "worker report");
}
