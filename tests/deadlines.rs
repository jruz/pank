use pank::{jobs, shell, tools};
use std::time::Duration;
use tokio::time;

#[tokio::test]
async fn shell_bounds_inherited_pipes_and_kills_the_group() {
    let worker = std::path::Path::new(env!("CARGO_BIN_EXE_pank"));
    pank::runtime::initialize(worker);
    let marker = std::env::temp_dir().join(format!("pank-orphan-{}", std::process::id()));
    let command = format!("(sleep 3; touch '{}') & exit 0", marker.display());
    let timeout: u64 = 1;
    let arguments = serde_json::json!({"command":command,"timeout":timeout}).to_string();
    let shell = tools::execute("bash", &arguments);
    let limit = Duration::from_secs(60);
    let result = time::timeout(limit, shell).await.expect("deadline");
    assert!(matches!(
        result,
        Err(tools::Error::Shell(shell::Error::Timeout(1)))
    ));
    let grace = Duration::from_secs(3);
    time::sleep(grace).await;
    assert!(!marker.try_exists().expect("marker"));
}

#[tokio::test]
async fn configured_deadline_and_overrides() {
    let worker = std::path::Path::new(env!("CARGO_BIN_EXE_pank"));
    pank::runtime::initialize(worker);
    let root = std::env::temp_dir().join(format!("pank-timeout-{}", std::process::id()));
    tokio::fs::create_dir(&root).await.expect("directory");
    let path = root.join("agent.gleam");
    let code = include_str!("../extensions/src/agent.gleam")
        .replace("t.Timeout -> d.Num(60)", "t.Timeout -> d.Num(1)");
    tokio::fs::write(&path, code).await.expect("policy");
    let policy = path.as_path();
    let file = Some(policy);
    let registry = jobs::Registry::default();
    for request in [
        r#"{"commands":[{"command":"printf ready; sleep 30"}],"timeout":0}"#,
        r#"{"commands":[{"command":"sleep 30"},{"command":"true"}]}"#,
        r#"{"commands":[{"command":"sleep 30"}]}"#,
        r#"{"commands":[{"command":"sleep 1.5"},{"command":"sleep 30"}],"timeout":4}"#,
        r#"{"commands":[{"command":"sleep 30"}],"timeout":2}"#,
    ] {
        let launched = jobs::dispatch(&registry, file, "background_start", request).await;
        assert!(launched.contains("1. Started"), "{launched}");
    }
    let check = async {
        let stalled = shell::text(file, r#"{"command":"sleep 30"}"#);
        let unlimited = shell::text(
            file,
            r#"{"command":"sleep 1.5; printf success","timeout":0}"#,
        );
        let (failure, success) = tokio::join!(stalled, unlimited);
        assert!(matches!(failure, Err(shell::Error::Timeout(1))));
        assert!(success.expect("unlimited").contains("success"));
        let notices: usize = 4;
        for _notice in 0..notices {
            jobs::next_notice(&registry).await;
        }
        let listing = jobs::dispatch(
            &registry,
            file,
            "background_list",
            r#"{"include_completed":true}"#,
        )
        .await;
        for expected in [
            "Background job 2\n1. Command timed out after 1s",
            "Background job 3\n1. Command timed out after 1s",
            "Background job 4\n1. Exited (0)",
            "2. Command timed out after 4s",
            "Background job 5\n1. Command timed out after 2s",
        ] {
            assert!(listing.contains(expected), "{listing}");
        }
        let status = jobs::dispatch(&registry, file, "background_status", r#"{"id":1}"#).await;
        assert!(status.contains("1. Running") && status.ends_with("ready"));
        let stop = jobs::dispatch(&registry, file, "background_stop", r#"{"id":1}"#).await;
        assert!(stop.contains("Stopped background job 1"));
        jobs::shutdown(&registry).await.expect("stop");
        let final_status =
            jobs::dispatch(&registry, file, "background_status", r#"{"id":1}"#).await;
        assert_eq!(final_status, "unknown background job: 1");
    };
    let limit = Duration::from_secs(60);
    time::timeout(limit, check).await.expect("commands settled");
    tokio::fs::remove_dir_all(root).await.expect("cleanup");
}
