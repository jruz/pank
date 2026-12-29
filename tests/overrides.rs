use clap::ValueEnum as _;
use pank::{
    hooks,
    modules::{self, Extension},
};
use std::path;
use tokio::fs;

fn root(name: &str) -> path::PathBuf {
    let id = std::process::id();
    std::env::temp_dir().join(format!("pank-overrides-{name}-{id}"))
}

async fn result(
    name: &str,
    extension: Extension,
    code: &str,
    function: &'static str,
    args: &[&str],
) -> Option<String> {
    let directory = root(name);
    let module = modules::file(extension);
    let file = directory.join(module);
    let parent = file.parent().expect("parent");
    fs::create_dir_all(parent).await.expect("directory");
    fs::write(&file, code).await.expect("override");
    let assembly = modules::scripts(extension, &directory).await;
    let scripts = assembly.expect("scripts");
    let outcome = hooks::invoke(scripts, function, args).await;
    fs::remove_dir_all(directory).await.expect("cleanup");
    outcome.expect("result")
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
async fn helpers_reach_bundled_functions() {
    let extension = Extension::Commands;
    for code in [
        r#"(define (base-alias command) (string-append "helper " command))"#,
        r#"(define (base-alias . commands) (string-append "helper " (car commands)))"#,
        r#"(define (base-alias command . rest) (string-append "helper " command))"#,
        r#"(define base-alias (lambda (command) (string-append "helper " command)))"#,
        r#"(begin (define label "helper ") (define (base-alias command) (string-append label command)))"#,
        "; \u{b7} multibyte
           (define original base-alias)
           (define (base-alias command) (if (original command) \"native\" (string-append \"helper \" command)))",
    ] {
        let reply = result("helper", extension, code, "handle-command", &["/hello"]).await;
        assert_eq!(reply.as_deref(), Some("helper /hello"), "{code}");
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
async fn rejects_scheme_provider_files() {
    let directory = root("provider");
    let providers = directory.join("providers");
    fs::create_dir_all(&providers).await.expect("directory");
    let path = providers.join("legacy.scm");
    fs::write(path, "").await.expect("provider");
    let error = pank::config::providers(&directory)
        .await
        .expect_err("legacy provider");
    assert!(error.to_string().contains("providers/legacy.gleam"));
    fs::remove_dir_all(directory).await.expect("cleanup");
}

#[tokio::test]
async fn full_copies_load_for_every_module() {
    for extension in Extension::value_variants() {
        let name = modules::file(*extension);
        if std::path::Path::new(name)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("gleam"))
        {
            continue;
        }
        let bundled = modules::source(*extension);
        let code = format!("{bundled}\n(define (loaded) \"yes\")");
        let text = result("copy", *extension, &code, "loaded", &[]).await;
        assert_eq!(text.as_deref(), Some("yes"), "{extension:?}");
    }
}
