use super::{
    commands::{self, CommandId},
    editor::{self, list, parts},
};
use crate::{
    boundary::{self, text, variant},
    primitives::{self, Module},
    run::{self, Value},
    schema::{self, Field},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    pub provider: String,
    pub model: String,
    pub effort: String,
    pub default_effort: bool,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Command {
    pub id: String,
    pub name: String,
    pub title: String,
    pub shortcut: String,
    pub help: String,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Key {
    pub name: String,
    pub saved: bool,
    pub environment: bool,
    pub selected: bool,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Account {
    pub name: String,
    pub email: String,
    pub active: bool,
    pub selected: bool,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum Panel {
    Closed,
    Loading,
    Saving,
    Failed(String),
    Listing(Vec<Key>, String, bool),
    Editing(Key, String, String),
    Deleting(Key, String),
    Subscriptions(String, String, String),
    Accounts(String, Vec<Account>, String),
    Logout(String, Account),
    SigningIn(String, String),
    RetryLogin(String, String),
    ReadingAccounts,
    UpdatingAccounts,
    RenameAccount(String, Account, String, String),
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Choice {
    pub label: String,
    pub hint: String,
    pub selected: bool,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum Menu {
    Hidden,
    Finding,
    Problem(String),
    Suggestions(Vec<Choice>),
    Palette(String, i64),
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Facts {
    pub commands: Vec<Command>,
    pub presets: Vec<Preset>,
    pub phase: String,
    pub frame: String,
    pub messages: String,
    pub reading: bool,
    pub menu: Menu,
    pub panel: Panel,
    pub targets: Vec<String>,
    pub roles: Vec<String>,
}
#[derive(Clone, Serialize, Deserialize)]
pub enum Action {
    Command(CommandId),
    Shortcut(editor::Shortcut),
}
#[derive(Default, Serialize, Deserialize)]
pub struct Span {
    pub style: String,
    pub text: String,
}
pub type Rows = Vec<Vec<Span>>;
#[derive(Default, Serialize, Deserialize)]
pub struct Dialog {
    pub modal: super::modal::Modal,
    pub focus: Option<usize>,
    pub cards: Vec<Rows>,
}
#[derive(Serialize, Deserialize)]
pub struct Selection {
    pub query: String,
    pub offset: i64,
    pub action: Action,
}
#[derive(Default, Serialize, Deserialize)]
pub struct View {
    pub prefix: String,
    pub working: Vec<Span>,
    pub scroll: Span,
    pub hint: String,
    pub selection: Option<Selection>,
    pub file_marker: String,
    pub menu: Rows,
    pub providers: Vec<String>,
    pub dialog: Dialog,
    pub presets: Vec<Preset>,
}

const SOURCE: &str = include_str!("../../../../extensions/src/pank/input.gleam");
const ENTRY: &str = "import pank/scenario
import pank/sample_input
import pank/input as i
import input
pub fn render(request: #(i.Facts, fn(String, String) -> Bool)) -> i.View {
  let #(data, contains_ignore_case) = request
  input.render(data, contains_ignore_case)
}
pub fn scenarios(_: Nil) -> List(scenario.Scenario(#(List(String), i.Facts))) { sample_input.input() }";
pub fn modules(source: &str) -> Vec<Module> {
    vec![
        primitives::module("pank/editor", editor::SOURCE),
        primitives::modal_module(),
        primitives::module("pank/input", SOURCE),
        primitives::module(
            "pank/scenario",
            include_str!("../../../../extensions/src/pank/scenario.gleam"),
        ),
        primitives::module(
            "pank/sample_input",
            include_str!("../../../../extensions/src/pank/sample_input.gleam"),
        ),
        primitives::module("input", source),
        primitives::module("pank_entry", ENTRY),
    ]
}

const COMMAND: [Field<Command>; 5] = [
    ("id: String", |c| text(&c.id)),
    ("name: String", |c| text(&c.name)),
    ("title: String", |c| text(&c.title)),
    ("shortcut: String", |c| text(&c.shortcut)),
    ("help: String", |c| text(&c.help)),
];
const PRESET: [Field<Preset>; 4] = [
    ("provider: String", |p| text(&p.provider)),
    ("model: String", |p| text(&p.model)),
    ("effort: String", |p| text(&p.effort)),
    ("default_effort: Bool", |p| Value::Boolean(p.default_effort)),
];
const KEY: [Field<Key>; 4] = [
    ("name: String", |k| text(&k.name)),
    ("saved: Bool", |k| Value::Boolean(k.saved)),
    ("environment: Bool", |k| Value::Boolean(k.environment)),
    ("selected: Bool", |k| Value::Boolean(k.selected)),
];
const CHOICE: [Field<Choice>; 3] = [
    ("label: String", |c| text(&c.label)),
    ("hint: String", |c| text(&c.hint)),
    ("selected: Bool", |c| Value::Boolean(c.selected)),
];
const FACTS: [Field<Facts>; 8] = [
    ("commands: List(Command)", |f| {
        let values = f.commands.iter().map(|c| schema::encode(c, COMMAND));
        run::list(values, None)
    }),
    ("presets: List(Preset)", |f| {
        let values = f.presets.iter().map(|p| schema::encode(p, PRESET));
        run::list(values, None)
    }),
    ("phase: String", |f| text(&f.phase)),
    ("frame: String", |f| text(&f.frame)),
    ("messages: String", |f| text(&f.messages)),
    ("reading: Bool", |f| Value::Boolean(f.reading)),
    ("menu: Menu", |f| menu(&f.menu)),
    ("panel: Panel", |f| panel(&f.panel)),
];
fn menu(data: &Menu) -> Value {
    let items = |choices: &[Choice]| {
        let values = choices.iter().map(|c| schema::encode(c, CHOICE));
        run::list(values, None)
    };
    match data {
        Menu::Hidden => variant(0, []),
        Menu::Finding => variant(1, []),
        Menu::Problem(s) => variant(2, [text(s)]),
        Menu::Suggestions(c) => variant(3, [items(c)]),
        Menu::Palette(q, offset) => variant(4, [text(q), Value::Integer(*offset)]),
    }
}
fn account(row: &Account) -> Value {
    variant(
        0,
        [
            text(&row.name),
            text(&row.email),
            Value::Boolean(row.active),
            Value::Boolean(row.selected),
        ],
    )
}
fn panel(data: &Panel) -> Value {
    let key = |k: &Key| schema::encode(k, KEY);
    match data {
        Panel::Closed => variant(0, []),
        Panel::Loading => variant(1, []),
        Panel::Saving => variant(2, []),
        Panel::Failed(s) => variant(3, [text(s)]),
        Panel::Listing(keys, s, changed) => variant(
            4,
            [
                {
                    let values = keys.iter().map(key);
                    run::list(values, None)
                },
                text(s),
                Value::Boolean(*changed),
            ],
        ),
        Panel::Editing(k, m, s) => variant(5, [key(k), text(m), text(s)]),
        Panel::Deleting(k, s) => variant(6, [key(k), text(s)]),
        Panel::Subscriptions(label, count, message) => {
            variant(7, [text(label), text(count), text(message)])
        }
        Panel::Accounts(label, items, message) => {
            let rows = items.iter().map(account);
            variant(8, [text(label), run::list(rows, None), text(message)])
        }
        Panel::Logout(label, item) => variant(9, [text(label), account(item)]),
        Panel::SigningIn(label, message) => variant(10, [text(label), text(message)]),
        Panel::RetryLogin(label, message) => variant(11, [text(label), text(message)]),
        Panel::ReadingAccounts => variant(12, []),
        Panel::UpdatingAccounts => variant(13, []),
        Panel::RenameAccount(label, item, draft, message) => {
            variant(14, [text(label), account(item), text(draft), text(message)])
        }
    }
}

pub(super) fn validate(module: &gleam_core::ast::TypedModule) -> Result<(), String> {
    schema::variants(
        module,
        "Account",
        &[(
            "Account",
            &[
                "name: String",
                "email: String",
                "active: Bool",
                "selected: Bool",
            ],
        )],
    )?;
    schema::record(module, "Facts", FACTS)?;
    schema::record(module, "Command", COMMAND)?;
    schema::record(module, "Preset", PRESET)?;
    schema::record(module, "Choice", CHOICE)?;
    schema::record(module, "Key", KEY)?;
    schema::variants(
        module,
        "Action",
        &[
            ("RunCommand", &["id: String"]),
            ("RunShortcut", &["shortcut: pank/editor.Shortcut"]),
        ],
    )?;
    schema::variants(
        module,
        "Panel",
        &[
            ("Closed", &[]),
            ("Loading", &[]),
            ("Saving", &[]),
            ("Failed", &["String"]),
            ("Listing", &["List(Key)", "String", "Bool"]),
            ("Editing", &["Key", "String", "String"]),
            ("Deleting", &["Key", "String"]),
            ("Subscriptions", &["String", "String", "String"]),
            ("Accounts", &["String", "List(Account)", "String"]),
            ("Logout", &["String", "Account"]),
            ("SigningIn", &["String", "String"]),
            ("RetryLogin", &["String", "String"]),
            ("ReadingAccounts", &[]),
            ("UpdatingAccounts", &[]),
            ("RenameAccount", &["String", "Account", "String", "String"]),
        ],
    )?;
    schema::variants(
        module,
        "Menu",
        &[
            ("Hidden", &[]),
            ("Finding", &[]),
            ("Problem", &["String"]),
            ("Suggestions", &["List(Choice)"]),
            ("Palette", &["String", "Int"]),
        ],
    )?;
    schema::variants(
        module,
        "Item",
        &[(
            "Item",
            &[
                "command: String",
                "title: String",
                "shortcut: String",
                "help: String",
                "action: Action",
            ],
        )],
    )?;
    schema::variants(
        module,
        "Provider",
        &[(
            "Provider",
            &["name: String", "label: String", "site: String"],
        )],
    )?;
    schema::variants(
        module,
        "Span",
        &[("Span", &["style: String", "text: String"])],
    )?;
    schema::variants(module, "Focus", &[("NoFocus", &[]), ("Focused", &["Int"])])?;
    schema::variants(
        module,
        "Dialog",
        &[(
            "Dialog",
            &[
                "modal: pank/modal.Modal",
                "focus: Focus",
                "cards: List(List(List(Span)))",
            ],
        )],
    )?;
    schema::variants(
        module,
        "Selection",
        &[("Unselected", &[]), ("Selected", &["Action"])],
    )?;
    schema::variants(
        module,
        "View",
        &[(
            "View",
            &[
                "prefix: String",
                "working: List(Span)",
                "scroll: Span",
                "hint: String",
                "selection: Selection",
                "file_marker: String",
                "menu: List(List(Span))",
                "providers: List(Provider)",
                "dialog: Dialog",
            ],
        )],
    )
}
fn action(value: &Value) -> Result<Action, String> {
    match parts(value)? {
        (0, [Value::Text(id)]) => {
            let parsed = commands::command_id(id)?;
            let selected = Action::Command(parsed);
            Ok(selected)
        }
        (1, [shortcut]) => {
            let parsed = editor::shortcut(shortcut)?;
            let selected = Action::Shortcut(parsed);
            Ok(selected)
        }
        _ => {
            let reason = "input.gleam: invalid palette action".to_owned();
            Err(reason)
        }
    }
}
fn span(value: &Value) -> Result<Span, String> {
    let (_, [Value::Text(style), Value::Text(content)]) = parts(value)? else {
        let reason = "input.gleam: invalid span".to_owned();
        return Err(reason);
    };
    Ok(Span {
        style: style.to_string(),
        text: content.to_string(),
    })
}
fn rows(value: &Value) -> Result<Rows, String> {
    list(value, |row| list(row, span))
}
fn dialog(value: &Value) -> Result<Dialog, String> {
    let (_, [modal, focus, cards]) = parts(value)? else {
        let reason = "input.gleam: invalid dialog".to_owned();
        return Err(reason);
    };
    let focus = match parts(focus)? {
        (0, []) => None,
        (1, [Value::Integer(index)]) => {
            let item = usize::try_from(*index).map_err(|error| error.to_string())?;
            Some(item)
        }
        _ => {
            let reason = "input.gleam: invalid focus".to_owned();
            return Err(reason);
        }
    };
    let cards = list(cards, rows)?;
    if focus.is_some_and(|index| index >= cards.len()) {
        let reason = "input.gleam: focus outside dialog".to_owned();
        return Err(reason);
    }
    Ok(Dialog {
        modal: super::modal::decode(modal)?,
        focus,
        cards,
    })
}
fn provider(value: &Value) -> Result<String, String> {
    let (_, [Value::Text(name), _, _]) = parts(value)? else {
        let reason = "input.gleam: invalid provider".to_owned();
        return Err(reason);
    };
    let name = name.to_string();
    Ok(name)
}
pub(super) fn render(
    program: &run::Program,
    modules: &[Module],
    facts: &Facts,
) -> Result<View, String> {
    let data = schema::encode(facts, FACTS);
    snapshot(program, modules, data, facts)
}

pub(super) fn snapshot(
    program: &run::Program,
    modules: &[Module],
    data: Value,
    facts: &Facts,
) -> Result<View, String> {
    let args = [data, Value::ContainsIgnoreCase].into();
    let data = Value::Tuple(args);
    let value = boundary::enter(program, modules, "render", data)?;
    let (
        _,
        [
            Value::Text(prefix),
            working,
            scroll,
            Value::Text(hint),
            selected,
            Value::Text(marker),
            menu,
            providers,
            panel,
        ],
    ) = parts(&value)?
    else {
        let reason = "input.gleam: invalid view".to_owned();
        return Err(reason);
    };
    if marker.is_empty() {
        let reason = "input.gleam: missing file marker".to_owned();
        return Err(reason);
    }
    let selection = match (parts(selected)?, &facts.menu) {
        ((0, []), _) => None,
        ((1, [chosen]), Menu::Palette(query, offset)) => Some(Selection {
            query: query.clone(),
            offset: *offset,
            action: action(chosen)?,
        }),
        _ => {
            let reason = "input.gleam: invalid palette selection".to_owned();
            return Err(reason);
        }
    };
    let view = View {
        prefix: prefix.to_string(),
        working: list(working, span)?,
        scroll: span(scroll)?,
        hint: hint.to_string(),
        selection,
        file_marker: marker.to_string(),
        menu: rows(menu)?,
        providers: list(providers, provider)?,
        dialog: dialog(panel)?,
        presets: facts.presets.clone(),
    };
    let scroll = std::iter::once(&view.scroll);
    let menu = view.menu.iter().flatten();
    let cards = view.dialog.cards.iter().flatten().flatten();
    let spans = view.working.iter().chain(scroll).chain(menu).chain(cards);
    for span in spans {
        if !facts.targets.contains(&span.style)
            && !span
                .style
                .split_whitespace()
                .all(|role| facts.roles.iter().any(|name| name == role))
        {
            return Err(format!("input.gleam: unknown style '{}'", span.style));
        }
    }
    Ok(view)
}
