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
async fn concurrent_checkpoint_creation_keeps_exactly_one_writer() {
    let root = root().await;
    let count: usize = 32;
    let barrier = tokio::sync::Barrier::new(count);
    let gate = std::sync::Arc::new(barrier);
    let runtime = tokio::runtime::Handle::current();
    let mut tasks = tokio::task::JoinSet::new();
    for writer in 0..count {
        let root = root.clone();
        let gate = std::sync::Arc::clone(&gate);
        let task = async move {
            let conversation = Conversation {
                history: vec![serde_json::json!({"role":"user","content":writer.to_string()})],
                ..Conversation::default()
            };
            gate.wait().await;
            let result = sessions::create(&root, "/project", "shared", &conversation).await;
            (conversation.history, result)
        };
        tasks.spawn_on(task, &runtime);
    }
    let mut winner = None;
    let mut rejected: usize = 0;
    while let Some(done) = tasks.join_next().await {
        let (history, result) = done.expect("writer task");
        match result {
            Ok(()) => {
                assert!(winner.is_none(), "only one publication succeeds");
                winner = Some(history);
            }
            Err(error) => {
                assert!(
                    matches!(&error, sessions::Error::Exists(id) if id == "shared"),
                    "{error}"
                );
                rejected += 1;
            }
        }
    }
    assert_eq!(rejected, count - 1);
    let saved = sessions::load(&root, "/project", "shared")
        .await
        .expect("winner");
    assert_eq!(saved.history, winner.expect("successful publication"));
    let directory = root.join("rust");
    let mut entries = fs::read_dir(directory).await.expect("checkpoints");
    assert_eq!(
        entries
            .next_entry()
            .await
            .expect("entry")
            .expect("winner")
            .file_name(),
        "shared.json"
    );
    assert!(
        entries
            .next_entry()
            .await
            .expect("no temporary files")
            .is_none()
    );
    fs::remove_dir_all(root).await.expect("cleanup");
}

#[tokio::test]
async fn checkpoint_readers_wait_for_publication_or_rollback() {
    let root = root().await;
    let original =
        serde_json::json!({"project":"/project","history":[{"role":"user","content":"original"}]});
    fixture(&root, "rust/original.json", &original, 10).await;
    let directory = root.clone();
    let locked = tokio::task::spawn_blocking(move || {
        let file = std::fs::File::open(directory).expect("session directory");
        file.lock().expect("publication lock");
        file
    })
    .await
    .expect("lock task");
    let provisional = serde_json::json!({"project":"/project","history":[{"role":"user","content":"unconfirmed"}]});
    fixture(&root, "rust/provisional.json", &provisional, 20).await;
    let load_task = sessions::resume(&root, "/project");
    let list_task = sessions::list(&root, "/project");
    let mut resume = Box::pin(load_task);
    let mut list = Box::pin(list_task);
    let delay = time::Duration::from_millis(50);
    let (loading, listing) = tokio::join!(
        tokio::time::timeout(delay, &mut resume),
        tokio::time::timeout(delay, &mut list),
    );
    assert!(loading.is_err(), "resume waits for confirmed publication");
    assert!(listing.is_err(), "listing waits for confirmed publication");
    let failed = root.join("rust/provisional.json");
    fs::remove_file(failed).await.expect("rollback");
    drop(locked);
    let (loaded, listed) = tokio::join!(resume, list);
    let loaded = loaded.expect("original session");
    assert_eq!(
        loaded.history,
        original
            .get("history")
            .expect("history")
            .as_array()
            .expect("messages")
            .clone()
    );
    assert_eq!(
        listed.expect("confirmed sessions"),
        "/resume original  (1 turn)"
    );
    fs::remove_dir_all(&root).await.expect("cleanup");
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
        assert!(matches!(
            sessions::create(&root, "/project", id, &Conversation::default()).await,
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

#[tokio::test]
async fn failed_replacement_activation_preserves_identity_and_conversation() {
    let root = root().await;
    let history = vec![serde_json::json!({"role":"user","content":"original"})];
    let conversation = Conversation {
        history,
        ..Conversation::default()
    };
    let directory = root.clone();
    let project = "/project".to_owned();
    let mut state = pank::session::new(directory, project, conversation).expect("session");
    pank::session::activate(&mut state).await.expect("activate");
    pank::session::save(&mut state).await.expect("checkpoint");
    let id = state.id.clone();
    let original = sessions::load(&root, "/project", &id)
        .await
        .expect("original checkpoint");
    let invalid = " ".to_owned();
    let replacement = Conversation {
        cache_key: Some(invalid),
        ..Conversation::default()
    };
    let result =
        pank::session::replace(&mut state, replacement, pank::session::Transition::Handoff).await;
    assert!(matches!(result, Err(pank::session::Error::Worker(_))));
    assert_eq!(state.id, id);
    assert_eq!(state.conversation, original);
    fs::remove_dir_all(root).await.expect("cleanup");
}

#[tokio::test]
async fn handoff_checkpoints_the_summary_before_replacing_the_session() {
    use std::os::unix::fs::PermissionsExt as _;

    let root = root().await;
    let directory = root.clone();
    let project = "/project".to_owned();
    let conversation = Conversation {
        history: vec![serde_json::json!({"role":"user","content":"original"})],
        ..Conversation::default()
    };
    let mut state = pank::session::new(directory, project, conversation).expect("session");
    pank::session::activate(&mut state).await.expect("activate");
    pank::session::save(&mut state).await.expect("checkpoint");
    let previous = state.id.clone();
    let original = sessions::load(&root, "/project", &previous)
        .await
        .expect("original");
    let summary = vec![serde_json::json!({"role":"user","content":"summary"})];
    let replacement = || Conversation {
        history: summary.clone(),
        ..Conversation::default()
    };
    let backup = root.with_extension("backup");
    fs::rename(&root, &backup).await.expect("move checkpoint");
    fs::write(&root, "blocked").await.expect("block saving");
    let fresh = replacement();
    let result =
        pank::session::replace(&mut state, fresh, pank::session::Transition::Handoff).await;
    assert!(matches!(result, Err(pank::session::Error::Sessions(_))));
    assert_eq!(state.id, previous);
    assert_eq!(state.conversation, original);
    fs::remove_file(&root).await.expect("unblock saving");
    fs::rename(&backup, &root)
        .await
        .expect("restore checkpoint");
    let checkpoints = root.join("rust");
    let restricted = std::fs::Permissions::from_mode(0o300);
    fs::set_permissions(&checkpoints, restricted)
        .await
        .expect("prevent directory sync");
    let partial = replacement();
    sessions::save(&root, "/project", "post-rename", &partial)
        .await
        .expect_err("directory sync must fail after publication");
    let published = checkpoints.join("post-rename.json");
    assert!(
        fs::try_exists(&published)
            .await
            .expect("published checkpoint")
    );
    fs::remove_file(published)
        .await
        .expect("remove failed probe");
    let unsynced = replacement();
    pank::session::replace(&mut state, unsynced, pank::session::Transition::Handoff)
        .await
        .expect_err("unsynced handoff");
    assert_eq!(state.id, previous);
    assert_eq!(state.conversation, original);
    let private = std::fs::Permissions::from_mode(0o700);
    fs::set_permissions(checkpoints, private)
        .await
        .expect("restore directory access");
    assert_eq!(
        sessions::resume(&root, "/project")
            .await
            .expect("continue original after failed publication"),
        original
    );
    let retry = replacement();
    pank::session::replace(&mut state, retry, pank::session::Transition::Handoff)
        .await
        .expect("handoff");
    assert_ne!(state.id, previous);
    assert_eq!(state.conversation.saved_id.as_ref(), Some(&state.id));
    assert_eq!(state.conversation.history, summary);
    assert_eq!(
        sessions::load(&root, "/project", &state.id)
            .await
            .expect("saved replacement"),
        state.conversation
    );
    assert!(matches!(
        sessions::create(&root, "/project", &previous, &state.conversation).await,
        Err(sessions::Error::Exists(_))
    ));
    assert_eq!(
        sessions::load(&root, "/project", &previous)
            .await
            .expect("saved original"),
        original
    );
    fs::remove_dir_all(root).await.expect("cleanup");
}
