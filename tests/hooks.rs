use pank_gleam::contracts::{
    self,
    listener::{Effect, Event, LISTENER, Reply, Request},
};
#[tokio::test]
async fn handlers_reload_and_fail_closed() {
    let binary = std::path::Path::new(env!("CARGO_BIN_EXE_pank"));
    let mut session = pank::handoff::session(binary);
    let source = include_str!("fixtures/read_override.gleam");
    let mut active = contracts::load(&mut session, &LISTENER, source)
        .await
        .expect("load");
    let registration = contracts::request(&mut active, Request::Register)
        .await
        .expect("register");
    let result = match registration {
        Reply::Registered {
            initial,
            subscriptions,
            ..
        } => {
            assert_eq!(subscriptions.len(), 2);
            Some(initial)
        }
        Reply::Updated { .. } => None,
    };
    let initial = result.expect("registration");
    let bad = source.replace("l.Respond", "l.Invalid");
    let rejected = contracts::load(&mut session, &LISTENER, &bad).await;
    assert!(rejected.is_err());
    let event = Event::Invoke {
        call: String::from("a"),
        name: String::from("read"),
        arguments: String::from("{}"),
        entries: String::from("{}"),
    };
    let request = Request::Update {
        state: initial,
        event,
    };
    let response = contracts::request(&mut active, request)
        .await
        .expect("active");
    assert!(
        matches!(response,Reply::Updated{effects,..} if matches!(effects.as_slice(),[Effect::Respond(Ok(_))]))
    );
}
