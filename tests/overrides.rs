use clap::ValueEnum as _;
use pank::modules::{self, Extension};
use std::path;
use tokio::fs;

fn root(name: &str) -> path::PathBuf {
    let id = std::process::id();
    std::env::temp_dir().join(format!("pank-overrides-{name}-{id}"))
}

#[tokio::test]
async fn constants_reach_bundled_functions() {
    let worker = path::Path::new(env!("CARGO_BIN_EXE_pank"));
    let mut session = pank::handoff::session(worker);
    let source = pank_gleam::contracts::context::SOURCE.replace("400_000", "1000");
    let contract = &pank_gleam::contracts::context::POLICY;
    let mut feature = pank_gleam::contracts::load(&mut session, contract, &source)
        .await
        .expect("load");
    for (input, expected) in [(Some(400), "600"), (Some(0), "1000"), (None, "--")] {
        let event = pank_gleam::contracts::context::Event::Usage {
            summary: String::new(),
            input,
            window: None,
            requests: Vec::new(),
        };
        let reply = pank_gleam::contracts::request(&mut feature, event)
            .await
            .expect("usage");
        let remaining = format!("{expected} input tokens left");
        assert!(
            matches!(reply,pank_gleam::contracts::context::Decision::Text(text) if text.contains(&remaining))
        );
    }
}

#[tokio::test]
async fn woodpecker_poll_sets_the_timer() {
    use pank_gleam::contracts::{
        self,
        listener::{Effect, Event, LISTENER, Reply, Request, Response},
    };
    let worker = path::Path::new(env!("CARGO_BIN_EXE_pank"));
    let mut session = pank::handoff::session(worker);
    let source =
        modules::source(Extension::Woodpecker).replace("const poll = 5000", "const poll = 42");
    let mut handler = contracts::load(&mut session, &LISTENER, &source)
        .await
        .expect("load");
    let registration = contracts::request(&mut handler, Request::Register)
        .await
        .expect("registration");
    let initial = match registration {
        Reply::Registered { initial, .. } => Some(initial),
        Reply::Updated { .. } => None,
    };
    let mut state = initial.expect("registered");
    let key = String::from("owner/repo branch main");
    let call = Event::Invoke {
        call: String::from("watch"),
        name: String::from("woodpecker_watch"),
        arguments: String::from(r#"{"repo":"owner/repo","branch":"main"}"#),
        entries: String::from("{}"),
    };
    let lookup = Event::Fetched {
        key: key.clone(),
        result: Response::Received(serde_json::json!({"id":7_u32})),
        now: 10,
    };
    let baseline = Event::Fetched {
        key: key.clone(),
        result: Response::Received(serde_json::json!([])),
        now: 11,
    };
    let mut effects = Vec::new();
    for event in [call, lookup, baseline] {
        let update = Request::Update { state, event };
        let response = contracts::request(&mut handler, update)
            .await
            .expect("watch");
        let outcome = match response {
            Reply::Updated {
                state: next,
                effects: changes,
            } => Some((next, changes)),
            Reply::Registered { .. } => None,
        };
        (state, effects) = outcome.expect("updated");
    }
    assert!(
        effects.iter().any(
            |effect| matches!(effect,Effect::Timer{milliseconds:42,key:label,..}if *label==key)
        )
    );
}

#[tokio::test]
async fn discovers_only_gleam_providers() {
    let directory = root("provider");
    let providers = directory.join("providers");
    fs::create_dir_all(&providers).await.expect("directory");
    let path = providers.join("legacy.scm");
    fs::write(path, "").await.expect("provider");
    let local = providers.join("local.gleam");
    fs::write(local, "").await.expect("provider");
    let names = pank::config::providers(&directory)
        .await
        .expect("providers");
    assert_eq!(
        names.into_iter().collect::<Vec<_>>(),
        ["providers/local.gleam"]
    );
    fs::remove_dir_all(directory).await.expect("cleanup");
}

#[test]
fn bundled_modules_have_gleam_sources() {
    for extension in Extension::value_variants() {
        let name = modules::file(*extension);
        let file = path::Path::new(name);
        assert!(file.extension().is_some_and(|ext| ext == "gleam"));
        assert_ne!(modules::source(*extension), "");
    }
}
