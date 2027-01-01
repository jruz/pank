use crossterm::event::{KeyEvent, KeyModifiers};
use pank_gleam::contracts::editor::{Binding, Bindings, Condition, Rule, Shortcut};

pub struct Event<'event> {
    pub armed: &'event str,
    pub character: bool,
    pub draft: &'event str,
    pub mode: &'event str,
    pub modifiers: KeyModifiers,
    pub name: &'event str,
    pub phase: &'event str,
}

#[must_use]
pub fn secret(key: KeyEvent, name: &str) -> Event<'_> {
    Event {
        name,
        modifiers: key.modifiers,
        character: false,
        mode: "api-keys",
        phase: "idle",
        armed: "false",
        draft: "",
    }
}

#[must_use]
pub fn navigation(key: KeyEvent, name: &str, bindings: &Bindings) -> Option<Binding> {
    let mut event = secret(key, name);
    event.mode = "list";
    match action(&event, &bindings.keys)? {
        Shortcut::Key { binding, .. } => Some(binding),
        Shortcut::Command(_) | Shortcut::Palette { .. } | Shortcut::SelectModel { .. } => None,
    }
}

#[must_use]
pub fn matches(event: &Event<'_>, conditions: &[Condition]) -> bool {
    conditions.iter().all(|test| match test {
        Condition::Key(key) => event.name == key,
        Condition::Control(pressed) => event.modifiers.contains(KeyModifiers::CONTROL) == *pressed,
        Condition::Alt(pressed) => event.modifiers.contains(KeyModifiers::ALT) == *pressed,
        Condition::Shift(pressed) => event.modifiers.contains(KeyModifiers::SHIFT) == *pressed,
        Condition::Character => event.character,
        Condition::Mode(mode) => event.mode == mode,
        Condition::Streaming => matches!(event.phase, "streaming" | "quota-paused"),
        Condition::QuotaPaused => event.phase == "quota-paused",
        Condition::Armed(state) => event.armed == state,
        Condition::Empty => event.draft.is_empty(),
        Condition::Draft(text) => event.draft.trim() == text,
        Condition::Prefix(prefix) => event.draft.trim().starts_with(prefix),
    })
}

pub fn action<A>(event: &Event<'_>, rules: &[Rule<A>]) -> Option<A>
where
    A: Clone,
{
    rules
        .iter()
        .find(|rule| matches(event, &rule.conditions))
        .map(|rule| rule.action.clone())
}
