use pank::{
    context::{self, Conversation},
    sessions,
};

use std::{path, sync::atomic, time};

use tokio::fs;

static FIXTURE_ID: atomic::AtomicU64 = atomic::AtomicU64::new(0);

async fn root() -> path::PathBuf {
    let serial = FIXTURE_ID.fetch_add(1, atomic::Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("pank-sessions-{}-{serial}", std::process::id()));
    fs::create_dir(&root).await.expect("fixture directory");
    root
}

async fn fixture(root: &path::Path, name: &str, data: &serde_json::Value, seconds: u64) {
    let file = root.join(name);
    let parent = file.parent().expect("fixture parent");
    fs::create_dir_all(parent).await.expect("fixture parents");
    let bytes = serde_json::to_vec(data).expect("fixture JSON");
    fs::write(&file, bytes).await.expect("fixture write");
    tokio::task::spawn_blocking(move || {
        let output = std::fs::OpenOptions::new()
            .write(true)
            .open(file)
            .expect("fixture timestamp file");
        let modified = time::UNIX_EPOCH + time::Duration::from_secs(seconds);
        output.set_modified(modified).expect("fixture timestamp");
    })
    .await
    .expect("fixture timestamp task");
}

#[tokio::test]
async fn jank_recovery_matches_metadata_and_preserves_originals() {
    let root = root().await;
    let history = serde_json::json!([
        {"role":"system","content":"original prelude"},
        {"role":"user","content":[{"type":"input_text","text":"omit me"}]},
        {"type":"function_call","call_id":"old","name":"shell","arguments":"{}"},
        {"type":"function_call_output","call_id":"old","output":"old output"},
        {"role":"assistant","content":"old answer"},
        {"role":"user","content":"keep me"},
        {"type":"function_call","call_id":"new","name":"shell","arguments":"{}"},
        {"type":"function_call_output","call_id":"new","output":"verbatim\noutput"},
        {"role":"assistant","content":[{"type":"output_text","text":"answer"}],"extra":"preserved"}
    ]);
    let omitted: u64 = 1;
    let original = serde_json::json!({
        "project":"/synthetic/project", "model":"legacy-model", "skills":["rust"],
        "history":history, "omitted":[omitted]
    });
    fixture(&root, "arbitrary-cpp-hash/legacy.json", &original, 20).await;
    fixture(
        &root,
        "other-hash/newer.json",
        &serde_json::json!({"project":"/synthetic/project-other","history":[],"omitted":[]}),
        30,
    )
    .await;
    fixture(
        &root,
        "another-hash/older.json",
        &serde_json::json!({"project":"/synthetic/project","history":[],"omitted":[]}),
        10,
    )
    .await;
    let file = root.join("arbitrary-cpp-hash/legacy.json");
    let before = fs::read(&file).await.expect("original bytes");
    let modified = fs::metadata(&file)
        .await
        .expect("original metadata")
        .modified()
        .expect("original modified time");
    let mut recovered = sessions::resume(&root, "/synthetic/project")
        .await
        .expect("recover Jank");
    let expected: Vec<_> = history
        .as_array()
        .expect("history array")
        .iter()
        .enumerate()
        .filter(|(index, _)| *index == 0 || *index >= 5)
        .map(|(_, item)| item.clone())
        .collect();
    assert_eq!(
        serde_json::json!(context::working(&recovered)),
        serde_json::json!(expected)
    );
    assert_eq!(serde_json::json!(recovered.history), history);
    assert!(recovered.cache_key.is_none());
    let key = "pank-stable".to_owned();
    recovered.cache_key = Some(key);
    sessions::save(&root, "/synthetic/project", "new-process", &recovered)
        .await
        .expect("save recovered history separately");
    assert_eq!(fs::read(&file).await.expect("unchanged original"), before);
    assert_eq!(
        fs::metadata(&file)
            .await
            .expect("unchanged metadata")
            .modified()
            .expect("unchanged modified time"),
        modified
    );
    let saved_id = "new-process".to_owned();
    recovered.saved_id = Some(saved_id);
    assert_eq!(
        sessions::resume(&root, "/synthetic/project")
            .await
            .expect("recover native history"),
        recovered
    );
    fs::remove_dir_all(root).await.expect("cleanup");
}

#[tokio::test]
async fn saves_are_private_atomic_checkpoints_with_distinct_session_ids() {
    use std::os::unix::fs::PermissionsExt as _;

    let parent = root().await;
    let root = parent.join("sessions");
    let first = vec![serde_json::json!({"role":"user","content":"first"})];
    sessions::save(
        &root,
        "/project",
        "process-one",
        &Conversation {
            history: first.clone(),
            ..Conversation::default()
        },
    )
    .await
    .expect("first checkpoint");
    let second = vec![
        serde_json::json!({"role":"user","content":"second"}),
        serde_json::json!({"type":"function_call_output","call_id":"x","output":"exact"}),
    ];
    sessions::save(
        &root,
        "/project",
        "process-one",
        &Conversation {
            history: second.clone(),
            ..Conversation::default()
        },
    )
    .await
    .expect("replace checkpoint");
    let first_file = root.join("rust/process-one.json");
    let bytes = fs::read(&first_file).await.expect("checkpoint");
    let data: serde_json::Value = serde_json::from_slice(&bytes).expect("complete JSON");
    assert_eq!(data.get("history"), Some(&serde_json::json!(second)));
    sessions::save(
        &root,
        "/project",
        "new-conversation",
        &Conversation {
            history: first,
            ..Conversation::default()
        },
    )
    .await
    .expect("new conversation");
    assert_eq!(
        fs::read(&first_file).await.expect("previous session"),
        bytes
    );
    for (file, mode) in [
        (&root, 0o700),
        (&root.join("rust"), 0o700),
        (&first_file, 0o600),
    ] {
        let actual = fs::metadata(file).await.expect("private metadata");
        assert_eq!(actual.permissions().mode() & 0o777, mode);
    }
    let directory = root.join("rust");
    let mut entries = fs::read_dir(directory).await.expect("saved files");
    let mut count: usize = 0;
    while let Some(entry) = entries.next_entry().await.expect("saved entry") {
        assert_eq!(entry.path().extension(), Some(std::ffi::OsStr::new("json")));
        count += 1;
    }
    assert_eq!(count, 2);
    fs::remove_dir_all(parent).await.expect("cleanup");
}

#[tokio::test]
async fn missing_project_and_invalid_sessions_are_explicit_errors() {
    let root = root().await;
    assert!(matches!(
        sessions::resume(&root.join("absent"), "/project").await,
        Err(sessions::Error::NotFound)
    ));
    fixture(
        &root,
        "flat.json",
        &serde_json::json!({"project":"/other","history":[]}),
        10,
    )
    .await;
    assert!(matches!(
        sessions::resume(&root, "/project").await,
        Err(sessions::Error::NotFound)
    ));
    for invalid in [
        serde_json::json!({"project":"/project","history":null}),
        serde_json::json!({"project":"/project","history":[],"omitted":["1"]}),
        serde_json::json!({"project":"/project","history":[],"omitted":null}),
    ] {
        fixture(&root, "flat.json", &invalid, 20).await;
        assert!(matches!(
            sessions::resume(&root, "/project").await,
            Err(sessions::Error::InvalidSession)
        ));
    }
    let file0 = root.join("flat.json");
    fs::write(file0, b"{").await.expect("malformed fixture");
    assert!(matches!(
        sessions::resume(&root, "/project").await,
        Err(sessions::Error::Json(_))
    ));
    fs::remove_dir_all(root).await.expect("cleanup");
}

#[tokio::test]
async fn invalid_ids_cannot_write_outside_session_directory() {
    let root = root().await;
    for id in ["", "..", "../escape", "/absolute", "a/b", "a\\b"] {
        assert!(matches!(
            sessions::save(&root, "/project", id, &Conversation::default()).await,
            Err(sessions::Error::InvalidId)
        ));
    }
    let mut entries = fs::read_dir(&root).await.expect("root entries");
    assert!(entries.next_entry().await.expect("empty root").is_none());
    fs::remove_dir_all(root).await.expect("cleanup");
}

#[tokio::test]
async fn flat_history_without_omissions_and_io_errors() {
    let root = root().await;
    let history = vec![serde_json::json!({"role":"user","content":"flat"})];
    fixture(
        &root,
        "flat.json",
        &serde_json::json!({"project":"/project","history":history}),
        10,
    )
    .await;
    let file1 = root.join("incomplete.tmp");
    fs::write(file1, b"{")
        .await
        .expect("interrupted write fixture");
    assert_eq!(
        sessions::resume(&root, "/project")
            .await
            .expect("flat recovery")
            .history,
        history
    );
    let file = root.join("flat.json");
    assert!(matches!(
        sessions::resume(&file, "/project").await,
        Err(sessions::Error::Io(_))
    ));
    assert!(matches!(
        sessions::save(
            &file,
            "/project",
            "valid",
            &Conversation {
                history,
                ..Conversation::default()
            }
        )
        .await,
        Err(sessions::Error::Io(_))
    ));
    fs::remove_dir_all(root).await.expect("cleanup");
}

#[tokio::test]
async fn named_recovery_is_scoped_to_native_project_checkpoints() {
    let root = root().await;
    let saved = Conversation::default();
    sessions::save(&root, "a", "here", &saved)
        .await
        .expect("save");
    sessions::save(&root, "b", "other", &saved)
        .await
        .expect("save other");
    assert_eq!(
        sessions::list(&root, "a").await.expect("list"),
        "/resume here  (0 turns)"
    );
    assert_eq!(
        sessions::load(&root, "a", "here").await.expect("load"),
        saved
    );
    assert!(matches!(
        sessions::load(&root, "a", "other").await,
        Err(sessions::Error::NotFound)
    ));
    assert!(matches!(
        sessions::load(&root, "a", "../other").await,
        Err(sessions::Error::InvalidId)
    ));
    fs::remove_dir_all(root).await.expect("cleanup");
}
