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

fn chain(extension: Extension) -> Extension {
    if matches!(extension, Extension::Models) {
        return Extension::Config;
    }
    if modules::file(extension).starts_with("providers/") || matches!(extension, Extension::Adapter)
    {
        return Extension::Providers;
    }
    extension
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
    let loaded = chain(extension);
    let assembly = modules::scripts(loaded, &directory).await;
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
    let code = r#"(define woodpecker-poll 42)
        (define (scheduled)
          (define watch (requested-watch '(("repo" "owner/repo") ("branch" "main"))))
          (define timer (assoc "timer" (receive-pipelines watch '())))
          (caddr timer))"#;
    let delay = result("poll", Extension::Woodpecker, code, "scheduled", &[]).await;
    assert_eq!(delay.as_deref(), Some("42"));
}

#[tokio::test]
async fn provider_helpers_reach_registered_fields() {
    let code = r#"(define (codex-quota-slot minutes) (string-append "slot " minutes))
        (define codex-models '(("custom" 1000 "low")))
        (define (inspect)
          (string-append (provider-call "codex" "quota-slot" "300") " "
            (car (car (provider-field "codex" 'models)))))"#;
    let text = result("provider", Extension::Codex, code, "inspect", &[]).await;
    assert_eq!(text.as_deref(), Some("slot 300 custom"));
}

#[tokio::test]
async fn full_copies_load_for_every_module() {
    for extension in Extension::value_variants() {
        if matches!(extension, Extension::Block | Extension::Config) {
            continue;
        }
        let bundled = modules::source(*extension);
        let code = format!("{bundled}\n(define (loaded) \"yes\")");
        let text = result("copy", *extension, &code, "loaded", &[]).await;
        assert_eq!(text.as_deref(), Some("yes"), "{extension:?}");
    }
}
