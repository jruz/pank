use super::{Contract, Request as ContractRequest};
pub use crate::adapters::listener::{
    Effect, Event, Operation, Outcome, Presentation, Preview, PromptKind, Reply, Request, Response,
    Scope, StartReason, State, Subscription, TurnOrigin, WorkerState,
};
use crate::adapters::listener::{answer, modules};
use std::marker::PhantomData;

pub const LISTENER: Contract<Request, Reply> = Contract {
    modules,
    request: ContractRequest::Listener,
    reply: PhantomData,
};

pub fn listener_previews(
    source: &str,
) -> Result<std::collections::BTreeMap<String, Preview>, String> {
    let modules = (LISTENER.modules)(source);
    let program = crate::compiler::standalone(&modules)?;
    match answer(&program, &modules, Request::Register)? {
        Reply::Registered { scenarios, .. } => Ok(scenarios),
        Reply::Updated { .. } => {
            let reason = "Expected registration".to_owned();
            Err(reason)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Presentation;
    use super::listener_previews as register;
    use crate::contracts::chat::Node;

    fn card_text(node: &Node) -> String {
        match node {
            Node::Text(text) => text.clone(),
            Node::Row(parts) => parts.iter().map(card_text).collect(),
            Node::Fit { child, .. } | Node::Style { child, .. } | Node::Target { child, .. } => {
                card_text(child)
            }
            other => panic!("Unexpected card content: {other:?}"),
        }
    }

    #[test]
    fn listener_scenarios_are_required_and_tool_replies_stay_private() -> Result<(), String> {
        let source = include_str!("../../../../tests/fixtures/shout.gleam");
        let missing = source.replace("pub fn scenarios", "pub fn examples");
        assert!(register(&missing).is_err());
        let scenarios = register(source)?;
        assert!(scenarios["loud"].rows.is_empty());
        let source = include_str!("../../../../extensions/src/listeners/exa.gleam");
        let scenarios = register(source)?;
        assert!(scenarios["unavailable"].rows.is_empty());
        Ok(())
    }

    #[test]
    fn bundled_scenarios_project_cards_and_messages() -> Result<(), String> {
        let source = include_str!("../../../../extensions/src/listeners/woodpecker.gleam");
        let scenarios = register(source)?;
        for name in [
            "waiting",
            "pending",
            "running",
            "failure",
            "monitoring-error",
        ] {
            let [Presentation::Cards(cards)] = scenarios[name].rows.as_slice() else {
                return Err(format!("Expected one card row for {name}"));
            };
            assert!(matches!(
                cards.as_slice(),
                [Node::Text(_), Node::Row(_), Node::Text(_)]
            ));
        }
        let source = include_str!("../../../../extensions/src/listeners/messenger.gleam");
        let scenarios = register(source)?;
        let [Presentation::Cards(cards)] = scenarios["incoming"].rows.as_slice() else {
            let reason = "Expected an incoming message card".into();
            return Err(reason);
        };
        let [Node::Column(rows), Node::Text(after)] = cards.as_slice() else {
            let reason = "Expected a card followed by one blank line".into();
            return Err(reason);
        };
        assert!(after.is_empty());
        let [Node::Text(before), header, body] = rows.as_slice() else {
            let reason = "Expected a blank line, header and message".into();
            return Err(reason);
        };
        assert!(before.is_empty());
        assert_eq!(card_text(header), " ↓ /test · alice  ");
        assert_eq!(card_text(body), "   Ready for review  ");
        assert!(scenarios["unread"].rows.is_empty());
        assert!(scenarios["unread"].facts.contains_key("unread"));
        Ok(())
    }
}
