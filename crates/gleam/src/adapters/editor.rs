use crate::{
    boundary, primitives,
    primitives::Module,
    run::{self, Value},
    schema,
};
use serde::{Deserialize, Serialize};
use std::num::NonZeroU16;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub enum Binding {
    Back,
    Backspace,
    Bottom,
    Cancel,
    Chat,
    Compact,
    ConfirmExit,
    Delete,
    DeleteLineEnd,
    DeleteLineStart,
    DeleteWordLeft,
    DeleteWordRight,
    Down,
    End,
    Exit,
    Full,
    Help,
    Home,
    Ignore,
    Insert,
    Interrupt,
    Left,
    MessagesDown,
    MessagesUp,
    Newline,
    PageDown,
    PageUp,
    Queue,
    Right,
    Steer,
    StopJobs,
    StopWorkers,
    Submit,
    ToggleFocus,
    ToggleScreen,
    ToggleMouse,
    ToggleOutput,
    ToggleTurn,
    Top,
    Up,
    WordLeft,
    WordRight,
    Yank,
    PreviousMessage,
    NextMessage,
    HalfPageUp,
    HalfPageDown,
    ArmTop,
    EditPrompt,
}
const BINDING: [(&str, Binding); 49] = [
    ("Back", Binding::Back),
    ("Backspace", Binding::Backspace),
    ("Bottom", Binding::Bottom),
    ("Cancel", Binding::Cancel),
    ("Chat", Binding::Chat),
    ("Compact", Binding::Compact),
    ("ConfirmExit", Binding::ConfirmExit),
    ("Delete", Binding::Delete),
    ("DeleteLineEnd", Binding::DeleteLineEnd),
    ("DeleteLineStart", Binding::DeleteLineStart),
    ("DeleteWordLeft", Binding::DeleteWordLeft),
    ("DeleteWordRight", Binding::DeleteWordRight),
    ("Down", Binding::Down),
    ("End", Binding::End),
    ("Exit", Binding::Exit),
    ("Full", Binding::Full),
    ("Help", Binding::Help),
    ("Home", Binding::Home),
    ("Ignore", Binding::Ignore),
    ("Insert", Binding::Insert),
    ("Interrupt", Binding::Interrupt),
    ("Left", Binding::Left),
    ("MessagesDown", Binding::MessagesDown),
    ("MessagesUp", Binding::MessagesUp),
    ("Newline", Binding::Newline),
    ("PageDown", Binding::PageDown),
    ("PageUp", Binding::PageUp),
    ("Queue", Binding::Queue),
    ("Right", Binding::Right),
    ("Steer", Binding::Steer),
    ("StopJobs", Binding::StopJobs),
    ("StopWorkers", Binding::StopWorkers),
    ("Submit", Binding::Submit),
    ("ToggleFocus", Binding::ToggleFocus),
    ("ToggleScreen", Binding::ToggleScreen),
    ("ToggleMouse", Binding::ToggleMouse),
    ("ToggleOutput", Binding::ToggleOutput),
    ("ToggleTurn", Binding::ToggleTurn),
    ("Top", Binding::Top),
    ("Up", Binding::Up),
    ("WordLeft", Binding::WordLeft),
    ("WordRight", Binding::WordRight),
    ("Yank", Binding::Yank),
    ("PreviousMessage", Binding::PreviousMessage),
    ("NextMessage", Binding::NextMessage),
    ("HalfPageUp", Binding::HalfPageUp),
    ("HalfPageDown", Binding::HalfPageDown),
    ("ArmTop", Binding::ArmTop),
    ("EditPrompt", Binding::EditPrompt),
];
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub enum Completion {
    Accept,
    Complete,
    Dismiss,
    Next,
    Previous,
}
const COMPLETION: [(&str, Completion); 5] = [
    ("Accept", Completion::Accept),
    ("Complete", Completion::Complete),
    ("Dismiss", Completion::Dismiss),
    ("Next", Completion::Next),
    ("Previous", Completion::Previous),
];
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub enum Secret {
    Back,
    Backspace,
    Clear,
    CopyLink,
    Delete,
    OpenBrowser,
    Rename,
    Submit,
}
const SECRET: [(&str, Secret); 8] = [
    ("Close", Secret::Back),
    ("Erase", Secret::Backspace),
    ("Clear", Secret::Clear),
    ("Remove", Secret::Delete),
    ("Save", Secret::Submit),
    ("CopyLink", Secret::CopyLink),
    ("OpenBrowser", Secret::OpenBrowser),
    ("Rename", Secret::Rename),
];
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub enum Gesture {
    Start,
    Extend,
    Copy,
    Cancel,
    Jump,
}
const GESTURE: [(&str, Gesture); 5] = [
    ("Start", Gesture::Start),
    ("Extend", Gesture::Extend),
    ("Copy", Gesture::Copy),
    ("CancelSelection", Gesture::Cancel),
    ("Jump", Gesture::Jump),
];
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub enum Pointer {
    Press,
    Drag,
    Release,
}
const POINTER: [(&str, Pointer); 3] = [
    ("Press", Pointer::Press),
    ("Drag", Pointer::Drag),
    ("Release", Pointer::Release),
];

#[derive(Clone, Serialize, Deserialize)]
pub enum Condition {
    Key(String),
    Control(bool),
    Alt(bool),
    Shift(bool),
    Character,
    Mode(String),
    Streaming,
    Armed(String),
    Empty,
    Draft(String),
    Prefix(String),
    QuotaPaused,
}
#[derive(Clone, Serialize, Deserialize)]
pub enum KeyBehavior {
    Edit,
    Consume,
    Latest,
}
#[derive(Clone, Serialize, Deserialize)]
pub enum Shortcut {
    Command(String),
    Key {
        binding: Binding,
        behavior: KeyBehavior,
    },
    Palette {
        consume: bool,
    },
    SelectModel {
        action: SelectionAction,
        consume: bool,
    },
}
#[derive(Clone, Serialize, Deserialize)]
pub enum SelectionAction {
    Named(String),
    Choose(usize),
}
#[derive(Serialize, Deserialize)]
pub struct Rule<A> {
    pub conditions: Vec<Condition>,
    pub action: A,
}
#[derive(Default, Serialize, Deserialize)]
pub struct Bindings {
    pub keys: Vec<Rule<Shortcut>>,
    pub completion: Vec<Rule<Completion>>,
    pub secrets: Vec<Rule<Secret>>,
}
#[derive(Serialize, Deserialize)]
pub struct MouseRule {
    pub event: Pointer,
    pub left: bool,
    pub label: bool,
    pub conditions: Vec<Condition>,
    pub action: Gesture,
}
#[derive(Serialize, Deserialize)]
pub struct Mouse {
    pub lines: NonZeroU16,
    pub rules: Vec<MouseRule>,
}

pub(super) const SOURCE: &str = include_str!("../../../../extensions/src/pank/editor.gleam");
pub fn keys_modules(source: &str) -> Vec<Module> {
    vec![
        primitives::modal_module(),
        primitives::module("pank/editor", SOURCE),
        primitives::module("keybindings", source),
        primitives::module(
            "pank_entry",
            "import pank/editor
import keybindings
pub fn keys(_: Nil) -> editor.Bindings { keybindings.bindings() }",
        ),
    ]
}

pub fn mouse_modules(source: &str) -> Vec<Module> {
    vec![
        primitives::module("pank/editor", SOURCE),
        primitives::module("mouse", source),
        primitives::module(
            "pank_entry",
            "import pank/editor
import mouse
pub fn mouse_rules(_: Nil) -> editor.Mouse { mouse.bindings() }",
        ),
    ]
}

pub(super) fn validate(module: &gleam_core::ast::TypedModule) -> Result<(), String> {
    let names = BINDING.map(|(name, _)| (name, &[][..]));
    schema::variants(module, "Binding", &names)?;
    let names = COMPLETION.map(|(name, _)| (name, &[][..]));
    schema::variants(module, "Completion", &names)?;
    let names = SECRET.map(|(name, _)| (name, &[][..]));
    schema::variants(module, "Secret", &names)?;
    let names = GESTURE.map(|(name, _)| (name, &[][..]));
    schema::variants(module, "Gesture", &names)?;
    let names = POINTER.map(|(name, _)| (name, &[][..]));
    schema::variants(module, "Pointer", &names)?;

    schema::variants(
        module,
        "Condition",
        &[
            ("Key", &["String"]),
            ("Control", &["Bool"]),
            ("Alt", &["Bool"]),
            ("Shift", &["Bool"]),
            ("Character", &[]),
            ("Mode", &["String"]),
            ("Streaming", &[]),
            ("Armed", &["String"]),
            ("Empty", &[]),
            ("Draft", &["String"]),
            ("Prefix", &["String"]),
            ("QuotaPaused", &[]),
        ],
    )?;
    schema::variants(
        module,
        "Shortcut",
        &[
            ("Edit", &["Binding"]),
            ("Consume", &["Binding"]),
            ("Latest", &["Binding"]),
            ("Palette", &[]),
            ("OpenPalette", &[]),
            ("Command", &["String"]),
            ("Model", &["String"]),
            ("ConsumeModel", &["String"]),
            ("Choose", &["Int"]),
        ],
    )?;
    schema::variants(
        module,
        "Rule",
        &[("Rule", &["conditions: List(Condition)", "action: a"])],
    )?;
    schema::variants(
        module,
        "Bindings",
        &[(
            "Bindings",
            &[
                "keys: List(Rule(Shortcut))",
                "completion: List(Rule(Completion))",
                "secrets: List(Rule(Secret))",
            ],
        )],
    )?;
    schema::variants(
        module,
        "MouseRule",
        &[(
            "MouseRule",
            &[
                "event: Pointer",
                "left: Bool",
                "label: Bool",
                "conditions: List(Condition)",
                "action: Gesture",
            ],
        )],
    )?;
    schema::variants(
        module,
        "Mouse",
        &[("Mouse", &["lines: Int", "rules: List(MouseRule)"])],
    )
}

pub(super) fn parts(value: &Value) -> Result<(usize, &[Value]), String> {
    let Value::Record(r) = value else {
        let reason = "Expected an editor record".to_owned();
        return Err(reason);
    };
    Ok((r.shape.index, &r.fields))
}
pub(super) fn list<T>(
    value: &Value,
    read: impl Fn(&Value) -> Result<T, String>,
) -> Result<Vec<T>, String> {
    let Value::List(items) = value else {
        let reason = "Expected an editor list".to_owned();
        return Err(reason);
    };
    run::items(items).map(read).collect()
}
fn unit<T: Copy>(value: &Value, choices: &[(&str, T)]) -> Result<T, String> {
    let (index, _) = parts(value)?;
    choices
        .get(index)
        .map(|(_, item)| *item)
        .ok_or_else(|| "Invalid editor variant".into())
}
pub(super) fn binding(value: &Value) -> Result<Binding, String> {
    unit(value, &BINDING)
}
fn condition(value: &Value) -> Result<Condition, String> {
    let result = match parts(value)? {
        (0, [Value::Text(s)]) if !s.is_empty() => {
            let value = s.to_string();
            Condition::Key(value)
        }
        (1, [Value::Boolean(b)]) => Condition::Control(*b),
        (2, [Value::Boolean(b)]) => Condition::Alt(*b),
        (3, [Value::Boolean(b)]) => Condition::Shift(*b),
        (4, []) => Condition::Character,
        (5, [Value::Text(s)]) => {
            let value = s.to_string();
            Condition::Mode(value)
        }
        (6, []) => Condition::Streaming,
        (7, [Value::Text(s)]) => {
            let value = s.to_string();
            Condition::Armed(value)
        }
        (8, []) => Condition::Empty,
        (9, [Value::Text(s)]) => {
            let value = s.to_string();
            Condition::Draft(value)
        }
        (10, [Value::Text(s)]) => {
            let value = s.to_string();
            Condition::Prefix(value)
        }
        (11, []) => Condition::QuotaPaused,
        _ => {
            let reason = "Expected a complete key condition".to_owned();
            return Err(reason);
        }
    };
    Ok(result)
}
pub(super) fn shortcut(value: &Value) -> Result<Shortcut, String> {
    let result = match parts(value)? {
        (index @ 0..=2, [item]) => Shortcut::Key {
            binding: unit(item, &BINDING)?,
            behavior: match index {
                0 => KeyBehavior::Edit,
                1 => KeyBehavior::Consume,
                _ => KeyBehavior::Latest,
            },
        },
        (index @ 3..=4, []) => Shortcut::Palette {
            consume: index == 4,
        },
        (5, [Value::Text(s)])
            if s.starts_with('/') && s.trim().len() > 1 && !s.contains(char::is_control) =>
        {
            let command = s.to_string();
            Shortcut::Command(command)
        }
        (index @ 6..=7, [Value::Text(s)]) if !s.trim().is_empty() && !s.starts_with("choose:") => {
            let name = s.to_string();
            Shortcut::SelectModel {
                action: SelectionAction::Named(name),
                consume: index == 7,
            }
        }
        (8, [Value::Integer(n)]) => {
            let index = usize::try_from(*n).map_err(|e| e.to_string())?;
            Shortcut::SelectModel {
                action: SelectionAction::Choose(index),
                consume: false,
            }
        }

        _ => {
            let reason =
                "Expected a complete shortcut with a slash command, model action or preset index"
                    .to_owned();
            return Err(reason);
        }
    };
    Ok(result)
}
fn rules<T>(
    value: &Value,
    read: impl Fn(&Value) -> Result<T, String>,
    wildcard: impl Fn(&T) -> bool,
) -> Result<Vec<Rule<T>>, String> {
    list(value, |rule| {
        let (_, [tests, item]) = parts(rule)? else {
            let reason = "keybindings.gleam: incomplete rule".to_owned();
            return Err(reason);
        };
        let conditions = list(tests, condition)?;
        let action = read(item)?;
        if !wildcard(&action)
            && !conditions
                .iter()
                .any(|test| matches!(test, Condition::Key(_) | Condition::Character))
        {
            let reason = "keybindings.gleam: missing key or character in shortcut".to_owned();
            return Err(reason);
        }
        Ok(Rule { conditions, action })
    })
}
pub(super) fn keys(program: &run::Program, modules: &[Module]) -> Result<Bindings, String> {
    let value = boundary::enter(program, modules, "keys", Value::Nil)?;
    let (_, [keys, completion, secrets]) = parts(&value)? else {
        let reason = "keybindings.gleam: expected Bindings".to_owned();
        return Err(reason);
    };
    let keys = rules(keys, shortcut, |action| {
        matches!(
            action,
            Shortcut::Key {
                binding: Binding::Ignore,
                ..
            }
        )
    })?;
    Ok(Bindings {
        keys,
        completion: rules(completion, |v| unit(v, &COMPLETION), |_| false)?,
        secrets: rules(secrets, |v| unit(v, &SECRET), |_| false)?,
    })
}
fn mouse_rule(value: &Value) -> Result<MouseRule, String> {
    let (
        _,
        [
            event,
            Value::Boolean(left),
            Value::Boolean(label),
            tests,
            action,
        ],
    ) = parts(value)?
    else {
        let reason = "mouse.gleam: incomplete rule".to_owned();
        return Err(reason);
    };
    Ok(MouseRule {
        event: unit(event, &POINTER)?,
        left: *left,
        label: *label,
        conditions: list(tests, condition)?,
        action: unit(action, &GESTURE)?,
    })
}
pub(super) fn mouse(program: &run::Program, modules: &[Module]) -> Result<Option<Mouse>, String> {
    let value = boundary::enter(program, modules, "mouse_rules", Value::Nil)?;
    let (_, [Value::Integer(lines), items]) = parts(&value)? else {
        let reason = "mouse.gleam: expected Mouse".to_owned();
        return Err(reason);
    };
    let invalid = || "mouse.gleam: expected 1 to 65535 scroll lines".to_owned();
    let lines = u16::try_from(*lines).map_err(|error| format!("{}: {error}", invalid()))?;
    let lines = NonZeroU16::new(lines).ok_or_else(invalid)?;

    let rules = list(items, mouse_rule)?;
    let mouse = Some(Mouse { lines, rules });
    Ok(mouse)
}
