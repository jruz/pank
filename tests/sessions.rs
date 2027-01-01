use pank::{
    context::{self, Conversation},
    sessions,
};

use std::{path, sync::atomic, time};

use tokio::fs;

static FIXTURE_ID: atomic::AtomicU64 = atomic::AtomicU64::new(0);

fn assert_conversation(actual: &Conversation, expected: &Conversation) {
    assert_eq!(actual.cache_key, expected.cache_key);
    assert_eq!(actual.history, expected.history);
    assert_eq!(actual.instructions, expected.instructions);
    assert_eq!(actual.last_input_tokens, expected.last_input_tokens);
    assert_eq!(actual.notice_starts, expected.notice_starts);
    assert_eq!(actual.omitted, expected.omitted);
    assert_eq!(actual.pending_notices, expected.pending_notices);
    assert_eq!(actual.saved_id, expected.saved_id);
    assert_eq!(actual.journal.revision, expected.journal.revision);
    assert_eq!(actual.journal.tip, expected.journal.tip);
    assert_eq!(actual.journal.records, expected.journal.records);
    assert_eq!(actual.journal.target, expected.journal.target);
}

async fn root() -> path::PathBuf {
    let binary = path::Path::new(env!("CARGO_BIN_EXE_pank"));
    pank::runtime::initialize(binary);
    let serial = FIXTURE_ID.fetch_add(1, atomic::Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("pank-sessions-{}-{serial}", std::process::id()));
    fs::create_dir(&root).await.expect("fixture directory");
    root
}

#[tokio::test]
async fn cancelled_tool_checkpoint_finishes_before_the_next_append() {
    let root = root().await;
    let mut saved = Conversation {
        journal: sessions::journal(&root, "p", "locked"),
        ..Conversation::default()
    };
    sessions::flush(&mut saved, true)
        .await
        .expect("initial commit");
    let file = fs::File::open(&root).await.expect("root").into_std().await;
    let lock = tokio::task::spawn_blocking(move || {
        file.lock().expect("lock");
        file
    })
    .await
    .expect("lock task");
    let call =
        serde_json::json!({"type":"function_call","call_id":"test","name":"read","arguments":"{}"});
    saved.history.push(call);
    saved.journal.records.insert(
        0,
        serde_json::json!({"type":"tool_call","callId":"test","name":"read","arguments":{}}),
    );
    let polled = {
        let pending = sessions::flush(&mut saved, false);
        tokio::pin!(pending);
        futures_util::poll!(pending)
    };
    assert!(polled.is_pending());
    assert!(saved.publication.is_some());
    drop(lock);
    sessions::complete(&mut saved)
        .await
        .expect("finish pending write");
    sessions::finish_pending(&mut saved, "cancelled");
    sessions::flush(&mut saved, false)
        .await
        .expect("commit cancellation");
    let resumed = sessions::load(&root, "p", "locked").await.expect("resume");
    assert_eq!(resumed.history.len(), 2);
    let record = resumed.journal.records.get(&1).expect("cancelled call");
    assert_eq!(record.get("status"), Some(&serde_json::json!("cancelled")));
    fs::remove_dir_all(root).await.expect("cleanup");
}

async fn fixture(root: &path::Path, name: &str, data: &serde_json::Value, seconds: u64) {
    let project = data
        .get("project")
        .and_then(serde_json::Value::as_str)
        .expect("project");
    let directory = sessions::directory(root, project);
    fs::create_dir_all(&directory)
        .await
        .expect("fixture directory");
    let file = directory.join(format!("{name}.jsonl"));
    let mut state = data.clone();
    let mut parent = name.to_owned();
    let mut bytes = format!(
        "{}\n",
        serde_json::json!({"type":"pank_session","id":name,"project":project,"version":1_u8})
    );
    if let Some(history) = state
        .get_mut("history")
        .and_then(serde_json::Value::as_array_mut)
    {
        for (index, item) in history.drain(..).enumerate() {
            let id = format!("message-{index}");
            let entry =
                serde_json::json!({"type":"message","id":id,"parentId":parent,"provider":item});
            let line = entry.to_string();
            bytes.push_str(&line);
            bytes.push('\n');
            parent = id;
        }
    }
    let checkpoint =
        serde_json::json!({"type":"checkpoint","id":"end","parentId":parent,"state":state});
    let line = checkpoint.to_string();
    bytes.push_str(&line);
    bytes.push('\n');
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

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn journal_recovery_matches_metadata_and_preserves_originals() {
    let root = root().await;
    let history = serde_json::json!([
        {"role":"system","content":"original prelude"},
        {"role":"user","content":[{"type":"input_text","text":"omit me"}]},
        {"type":"function_call","call_id":"old","name":"bash","arguments":"{}"},
        {"type":"function_call_output","call_id":"old","output":"old output"},
        {"role":"assistant","content":"old answer"},
        {"role":"user","content":"keep me"},
        {"type":"function_call","call_id":"new","name":"bash","arguments":"{}"},
        {"type":"function_call_output","call_id":"new","output":"verbatim\noutput"},
        {"role":"assistant","content":[{"type":"output_text","text":"answer"}],"extra":"preserved"}
    ]);
    let omitted: u64 = 1;
    let original = serde_json::json!({
        "project":"/synthetic/project",
        "history":history, "omitted":[omitted]
    });
    fixture(&root, "latest", &original, 20).await;
    fixture(
        &root,
        "newer",
        &serde_json::json!({"project":"/synthetic/project-other","history":[],"omitted":[]}),
        30,
    )
    .await;
    fixture(
        &root,
        "older",
        &serde_json::json!({"project":"/synthetic/project","history":[],"omitted":[]}),
        10,
    )
    .await;
    let file = sessions::directory(&root, "/synthetic/project").join("latest.jsonl");
    let before = fs::read(&file).await.expect("original bytes");
    let modified = fs::metadata(&file)
        .await
        .expect("original metadata")
        .modified()
        .expect("original modified time");
    let mut recovered = sessions::resume(&root, "/synthetic/project")
        .await
        .expect("recover journal");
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
    let mut resumed = sessions::resume(&root, "/synthetic/project")
        .await
        .expect("recover native history");
    assert_eq!(resumed.saved_id.take().as_deref(), Some("new-process"));
    resumed.journal = sessions::Journal::default();
    recovered.saved_id = None;
    recovered.journal = sessions::Journal::default();
    assert_conversation(&resumed, &recovered);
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
    let directory = sessions::directory(&root, "/project");
    let first_file = directory.join("process-one.jsonl");
    let prefix = fs::read(&first_file).await.expect("first turn");
    let mut resumed = sessions::resume(&root, "/project").await.expect("resume");
    resumed
        .history
        .push(serde_json::json!({"role":"user","content":"second"}));
    sessions::flush(&mut resumed, false).await.expect("append");
    let bytes = fs::read(&first_file).await.expect("session");
    assert!(bytes.starts_with(&prefix));
    assert!(bytes.len() > prefix.len());
    let restored = sessions::resume(&root, "/project")
        .await
        .expect("second turn");
    assert_eq!(restored.history, resumed.history);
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
    for (file, mode) in [(&root, 0o700), (&directory, 0o700), (&first_file, 0o600)] {
        let actual = fs::metadata(file).await.expect("private metadata");
        assert_eq!(actual.permissions().mode() & 0o777, mode);
    }

    let mut entries = fs::read_dir(directory).await.expect("saved files");
    let mut count: usize = 0;
    while let Some(entry) = entries.next_entry().await.expect("saved entry") {
        assert_eq!(
            entry.path().extension(),
            Some(std::ffi::OsStr::new("jsonl"))
        );
        count += 1;
    }
    assert_eq!(count, 2);
    fs::remove_dir_all(parent).await.expect("cleanup");
}

#[tokio::test]
async fn branches_share_a_prefix_and_reject_stale_appends() {
    let root = root().await;
    let mut saved = Conversation {
        journal: sessions::journal(&root, "p", "tree"),
        history: vec![serde_json::json!({"role":"user","content":"shared"})],
        ..Conversation::default()
    };
    sessions::flush(&mut saved, true).await.expect("prefix");
    let fork = format!("tree@{}", saved.journal.tip.as_ref().expect("prefix id"));
    saved.omitted.insert(1);
    saved
        .history
        .push(serde_json::json!({"role":"user","content":"left"}));
    sessions::flush(&mut saved, false).await.expect("left");
    let left = format!("tree@{}", saved.journal.tip.as_ref().expect("left id"));
    let mut right = sessions::load(&root, "p", &fork).await.expect("fork");
    assert!(right.omitted.is_empty());
    right
        .history
        .push(serde_json::json!({"role":"user","content":"right"}));
    sessions::flush(&mut right, false).await.expect("right");
    assert!(matches!(
        sessions::flush(&mut saved, false).await,
        Err(sessions::Error::Conflict)
    ));
    let restored = sessions::load(&root, "p", &left)
        .await
        .expect("left branch");
    assert_eq!(restored.history, saved.history);
    assert_eq!(restored.omitted, saved.omitted);
    let active = sessions::resume(&root, "p").await.expect("right branch");
    assert_eq!(active.history, right.history);
    assert_eq!(active.omitted, right.omitted);
    let file = sessions::directory(&root, "p").join("tree.jsonl");
    let text = fs::read_to_string(file).await.expect("tree");
    assert_eq!(text.matches("shared").count(), 1);
    fs::remove_dir_all(root).await.expect("cleanup");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn incomplete_tail_restores_pending_calls_without_repeating_results() {
    use serde_json::json;
    use tokio::io::AsyncWriteExt as _;
    let root = root().await;
    let mut saved = Conversation {
        journal: sessions::journal(&root, "p", "tools"),
        history: vec![
            json!({"type":"function_call","call_id":"a","arguments":"{}","name":"outer"}),
            json!({"type":"function_call","call_id":"b","arguments":"{}","name":"inner","parentCallId":"a"}),
            json!({"type":"function_call_output","call_id":"b","output":"done"}),
        ],
        ..Conversation::default()
    };
    saved.journal.records.insert(2,json!({"type":"tool_result","callId":"b","content":"done","status":"success","details":"private","durationMs":27_u64}));
    sessions::flush(&mut saved, true).await.expect("commit");
    let file = sessions::directory(&root, "p").join("tools.jsonl");
    let mut output = fs::OpenOptions::new()
        .append(true)
        .open(file)
        .await
        .expect("open");
    output
        .write_all(b"{\"type\":")
        .await
        .expect("partial append");
    output.flush().await.expect("flush");
    let mut resumed = sessions::resume(&root, "p").await.expect("recover");
    assert_eq!(resumed.history.len(), 4);
    assert!(
        !serde_json::to_string(&resumed.history)
            .expect("wire")
            .contains("private")
    );
    sessions::flush(&mut resumed, false).await.expect("repair");
    let restored = sessions::resume(&root, "p").await.expect("reopen");
    assert_eq!(restored.history, resumed.history);
    let branch = format!(
        "tools@{}",
        saved.journal.tip.as_ref().expect("tool checkpoint")
    );
    let mut fork = sessions::load(&root, "p", &branch)
        .await
        .expect("tool fork");
    assert_eq!(
        fork.journal.records.get(&1),
        restored.journal.records.get(&1)
    );
    sessions::flush(&mut fork, false).await.expect("switch");
    let call = restored.journal.records.get(&1).expect("inner");
    assert_eq!(call.get("parentCallId"), Some(&json!("a")));
    let mut view = pank::tool_log::History::default();
    let items = pank::tool_log::view(&restored);
    pank::tool_log::replay(&mut view, &items);
    let cards = pank::tool_log::recent(&view)
        .map(|index| {
            match pank::tool_log::card(&view, index) {
                Some(pank::tool_log::Card::Tool(tool)) => Some(tool),
                Some(pank::tool_log::Card::Notice(_)) | None => None,
            }
            .expect("tool call")
        })
        .collect::<Vec<_>>();
    let [inner, outer]: &[_; 2] = cards.as_slice().try_into().expect("two tools");
    assert_eq!(pank::tool_log::label_text(outer), "outer [interrupted]");
    assert_eq!(pank::tool_log::output(inner), Some("private"));
    assert_eq!(
        pank::tool_log::elapsed(inner),
        Some(time::Duration::from_millis(27))
    );
    fs::remove_dir_all(root).await.expect("cleanup");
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
    let directory = sessions::directory(&root, "/project");
    let mut entries = fs::read_dir(directory).await.expect("checkpoints");
    assert_eq!(
        entries
            .next_entry()
            .await
            .expect("entry")
            .expect("winner")
            .file_name(),
        "shared.jsonl"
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
    fixture(&root, "original", &original, 10).await;
    let directory = root.clone();
    let locked = tokio::task::spawn_blocking(move || {
        let file = std::fs::File::open(directory).expect("session directory");
        file.lock().expect("publication lock");
        file
    })
    .await
    .expect("lock task");
    let provisional = serde_json::json!({"project":"/project","history":[{"role":"user","content":"unconfirmed"}]});
    fixture(&root, "provisional", &provisional, 20).await;
    let load_task = sessions::resume(&root, "/project");
    let list_task = sessions::entries(&root, "/project");
    let mut resume = Box::pin(load_task);
    let mut list = Box::pin(list_task);
    let delay = time::Duration::from_millis(50);
    let (loading, listing) = tokio::join!(
        tokio::time::timeout(delay, &mut resume),
        tokio::time::timeout(delay, &mut list),
    );
    assert!(loading.is_err(), "resume waits for confirmed publication");
    assert!(listing.is_err(), "listing waits for confirmed publication");
    let failed = sessions::directory(&root, "/project").join("provisional.jsonl");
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
    let entries = listed.expect("confirmed sessions");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries.first().expect("entry").id, "original");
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
        "flat",
        &serde_json::json!({"project":"/other","history":[]}),
        10,
    )
    .await;
    assert!(matches!(
        sessions::resume(&root, "/project").await,
        Err(sessions::Error::NotFound)
    ));
    for invalid in [
        serde_json::json!({"project":"/project","missing":null}),
        serde_json::json!({"project":"/project","history":[],"omitted":["1"]}),
        serde_json::json!({"project":"/project","history":[],"omitted":null}),
    ] {
        fixture(&root, "flat", &invalid, 20).await;
        assert!(matches!(
            sessions::resume(&root, "/project").await,
            Err(sessions::Error::InvalidSession)
        ));
    }
    let file0 = sessions::directory(&root, "/project").join("flat.jsonl");
    fs::write(file0, b"{\n").await.expect("malformed fixture");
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
        "flat",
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
    let file = sessions::directory(&root, "/project").join("flat.jsonl");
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
    fixture(
        &root,
        "older",
        &serde_json::json!({"project":"a","history":[]}),
        1,
    )
    .await;
    let entries = sessions::entries(&root, "a").await.expect("list");
    let ids: Vec<_> = entries.iter().map(|entry| entry.id.as_str()).collect();
    assert_eq!(ids, ["here", "older"]);
    assert_eq!(
        sessions::load(&root, "a", "here")
            .await
            .expect("load")
            .history,
        saved.history
    );
    assert!(matches!(
        sessions::load(&root, "a", "other").await,
        Err(sessions::Error::Unknown(id)) if id == "other"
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
        pank::session::replace(&mut state, replacement, pank::session::Transition::Switch).await;
    assert!(matches!(result, Err(pank::session::Error::Worker(_))));
    assert_eq!(state.id, id);
    assert_conversation(&state.conversation, &original);
    fs::remove_dir_all(root).await.expect("cleanup");
}

#[tokio::test]
async fn handoff_keeps_the_saved_transcript_and_session_identity() {
    use std::os::unix::fs::PermissionsExt as _;

    let root = root().await;
    let directory = root.clone();
    let project = "/project".to_owned();
    let conversation = Conversation {
        history: vec![
            serde_json::json!({"role":"user","content":"original"}),
            serde_json::json!({"role":"assistant","content":"answer"}),
        ],
        ..Conversation::default()
    };
    let mut state = pank::session::new(directory, project, conversation).expect("session");
    pank::session::activate(&mut state).await.expect("activate");
    pank::session::save(&mut state).await.expect("checkpoint");
    let previous = state.id.clone();
    let original = sessions::load(&root, "/project", &previous)
        .await
        .expect("original");
    let backup = root.with_extension("backup");
    fs::rename(&root, &backup).await.expect("move checkpoint");
    fs::write(&root, "blocked").await.expect("block saving");
    let answered = context::unanswered(&state.conversation);
    let roles = std::collections::BTreeSet::new();
    let cut = context::projection(&state.conversation, answered, roles);
    let pointer = serde_json::json!({"role":"developer","content":format!("Read sessions_read({{ id: \"{previous}\" }})")});
    let candidate = cut.clone();
    let message = pointer.clone();
    let failed = sessions::publish_projection(&mut state.conversation, candidate, message).await;
    failed.expect_err("blocked journal");
    assert!(state.conversation.compaction.is_none());
    assert_eq!(
        context::working(&state.conversation),
        context::working(&original)
    );
    assert_eq!(state.id, previous);
    assert_conversation(&state.conversation, &original);
    fs::remove_file(&root).await.expect("unblock saving");
    fs::rename(&backup, &root)
        .await
        .expect("restore checkpoint");
    let checkpoints = sessions::directory(&root, "/project");
    let restricted = std::fs::Permissions::from_mode(0o300);
    fs::set_permissions(&checkpoints, restricted)
        .await
        .expect("prevent directory sync");
    let partial = Conversation {
        history: original.history.clone(),
        ..Conversation::default()
    };
    sessions::save(&root, "/project", "post-rename", &partial)
        .await
        .expect_err("directory sync must fail after publication");
    let published = checkpoints.join("post-rename.jsonl");
    assert!(!fs::try_exists(published).await.expect("rolled back"));
    assert_eq!(state.id, previous);
    assert_conversation(&state.conversation, &original);
    let private = std::fs::Permissions::from_mode(0o700);
    fs::set_permissions(checkpoints, private)
        .await
        .expect("restore directory access");
    let resumed = sessions::resume(&root, "/project")
        .await
        .expect("continue original after failed publication");
    assert_conversation(&resumed, &original);
    let retry = pointer.clone();
    sessions::publish_projection(&mut state.conversation, cut, retry)
        .await
        .expect("save projection");
    assert_eq!(state.id, previous);
    assert_eq!(state.conversation.saved_id.as_ref(), Some(&state.id));
    let replay = sessions::load(&root, "/project", &previous)
        .await
        .expect("saved handoff");
    assert_conversation(&replay, &state.conversation);
    assert!(replay.history.starts_with(&original.history));
    assert_eq!(context::working(&replay), [&pointer]);
    assert!(matches!(
        sessions::create(&root, "/project", &previous, &state.conversation).await,
        Err(sessions::Error::Exists(_))
    ));
    fs::remove_dir_all(root).await.expect("cleanup");
}
