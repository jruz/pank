use clap::{Arg, ArgMatches, Command};
use std::{collections::BTreeMap, io};
use steel::{
    parser::{ast::ExprKind, parser::Parser, tokens::TokenType},
    rvals::SteelVal,
    steel_vm::{engine::Engine, register_fn::RegisterFn as _},
};

#[derive(Debug, Default)]
pub struct Settings(BTreeMap<String, Setting>);

#[derive(Debug)]
struct Setting {
    overridden: bool,
    value: Value,
}

#[derive(Debug)]
enum Value {
    Boolean(bool),
    Integer(isize),
    Text(String),
}

pub struct Declaration {
    default: Value,
    help: String,
    name: String,
}

fn text(form: &ExprKind) -> Option<&str> {
    if let ExprKind::Atom(atom) = form
        && let TokenType::StringLiteral(value) = &atom.syn.ty
    {
        return Some(value);
    }
    None
}

fn literal(source: &str, kind: &str, form: &ExprKind) -> Option<Value> {
    let ExprKind::Atom(atom) = form else {
        return None;
    };
    let literal = match (kind, &atom.syn.ty) {
        ("boolean", TokenType::BooleanLiteral(value)) => Value::Boolean(*value),
        ("integer", TokenType::Number(_)) => {
            let range = atom.syn.span.range();
            let digits = source.get(range)?;
            let Ok(value) = digits.parse() else {
                return None;
            };
            Value::Integer(value)
        }
        ("string", TokenType::StringLiteral(value)) => {
            let string = value.to_string();
            Value::Text(string)
        }
        _ => return None,
    };
    Some(literal)
}

fn valid(name: &str) -> bool {
    name.starts_with(|letter: char| letter.is_ascii_lowercase())
        && name.split('-').all(|word| {
            !word.is_empty()
                && word
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        })
}

fn declaration(source: &str, args: &[ExprKind]) -> Option<Declaration> {
    let [name, kind, value, description] = args else {
        return None;
    };
    let name = text(name).filter(|key| valid(key))?.to_owned();
    let help = text(description)?.trim().to_owned();
    if help.is_empty() || help.contains(char::is_control) {
        return None;
    }
    let kind = text(kind)?;
    let default = literal(source, kind, value)?;
    Some(Declaration {
        default,
        help,
        name,
    })
}

fn quoted(head: &ExprKind) -> bool {
    matches!(head, ExprKind::Atom(atom) if atom.syn.ty == TokenType::Quote)
        || head.atom_identifier().is_some_and(|id| {
            matches!(
                id.resolve(),
                "quote" | "quasiquote" | "syntax" | "quasisyntax"
            )
        })
}

fn collect(source: &str, form: &ExprKind, declarations: &mut Vec<Declaration>) -> io::Result<()> {
    if let ExprKind::List(list) = form
        && let Some((head, args)) = list.args.split_first()
        && !quoted(head)
    {
        if head
            .atom_identifier()
            .is_some_and(|id| id.resolve() == "extension-flag")
        {
            let flag = declaration(source, args).ok_or_else(|| {
                io::Error::other("Invalid extension-flag: expected a lowercase kebab-case name, type (boolean, integer or string), matching literal and help text")
            })?;
            declarations.push(flag);
        } else {
            for item in &list.args {
                collect(source, item, declarations)?;
            }
        }
    }
    Ok(())
}

pub fn parse(source: &str) -> io::Result<Vec<Declaration>> {
    let mut declarations = Vec::new();
    if source.contains("extension-flag") {
        let forms = Parser::parse_without_lowering(source).map_err(|error| {
            let location = error.span();
            let reason = format!("Cannot parse extension flags at {location:?}");
            io::Error::other(reason)
        })?;
        for form in &forms {
            collect(source, form, &mut declarations)?;
        }
    }
    Ok(declarations)
}

fn argument(flag: &Declaration) -> Arg {
    let id = flag.name.clone();
    let name = flag.name.clone();
    let help = flag.help.clone();
    let arg = Arg::new(id)
        .long(name)
        .help(help)
        .help_heading("Extension options");
    match flag.default {
        Value::Boolean(_) => arg
            .value_name("BOOL")
            .num_args(0..=1)
            .default_missing_value("true")
            .value_parser(clap::value_parser!(bool)),
        Value::Integer(_) => arg
            .value_name("INTEGER")
            .allow_negative_numbers(true)
            .value_parser(clap::value_parser!(isize)),
        Value::Text(_) => arg.value_name("TEXT"),
    }
}

pub fn extend(mut command: Command, flags: &[Declaration]) -> io::Result<Command> {
    for flag in flags {
        let name = flag.name.as_str();
        if matches!(name, "help" | "version")
            || command
                .get_arguments()
                .any(|arg| arg.get_long() == Some(name) || arg.get_id() == name)
            || command.get_groups().any(|group| group.get_id() == name)
        {
            let reason = format!("Duplicate flag --{name}");
            let error = io::Error::other(reason);
            return Err(error);
        }
        let option = argument(flag);
        command = command.arg(option);
    }
    Ok(command)
}

pub fn settings(flags: Vec<Declaration>, matches: &mut ArgMatches) -> Settings {
    let values = flags
        .into_iter()
        .map(|flag| {
            let name = flag.name;
            let selected = match flag.default {
                Value::Boolean(_) => matches.remove_one(&name).map(Value::Boolean),
                Value::Integer(_) => matches.remove_one(&name).map(Value::Integer),
                Value::Text(_) => matches.remove_one(&name).map(Value::Text),
            };
            let (value, overridden) = match selected {
                Some(value) => (value, true),
                None => (flag.default, false),
            };
            (name, Setting { overridden, value })
        })
        .collect();
    Settings(values)
}

pub fn register(engine: &mut Engine, settings: &'static Settings) {
    engine.register_fn(
        "extension-flag",
        move |name: String, _kind: String, default: SteelVal, _help: String| {
            let Some(setting) = settings.0.get(&name) else {
                return default;
            };
            match &setting.value {
                Value::Boolean(value) => SteelVal::BoolV(*value),
                Value::Integer(value) => SteelVal::IntV(*value),
                Value::Text(value) => {
                    let text = value.clone().into();
                    SteelVal::StringV(text)
                }
            }
        },
    );
}

#[must_use]
pub fn report(settings: &Settings) -> BTreeMap<&str, serde_json::Value> {
    settings
        .0
        .iter()
        .map(|(name, setting)| {
            let source = if setting.overridden {
                "cli"
            } else {
                "extension"
            };
            let value = match setting.value {
                Value::Boolean(value) => serde_json::json!(value),
                Value::Integer(value) => serde_json::json!(value),
                Value::Text(_) => serde_json::json!("[redacted]"),
            };
            let entry = serde_json::json!({"value":value,"source":source});
            (name.as_str(), entry)
        })
        .collect()
}
