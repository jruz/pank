use std::{collections::BTreeSet, iter, ops};
use steel::parser::{
    ast::{ExprKind, List},
    interner::InternedString,
    parser::{ParseError, Parser, SyntaxObject},
    tokens::TokenType,
};

struct Definition {
    closing: &'static str,
    head: ops::Range<usize>,
    name: String,
    opening: String,
    tail: usize,
}

fn symbol(form: &ExprKind) -> Option<&SyntaxObject> {
    let ExprKind::Atom(atom) = form else {
        return None;
    };
    Some(&atom.syn)
}

fn identifier(form: &ExprKind) -> Option<(&InternedString, ops::Range<usize>)> {
    let name = form.atom_identifier()?;
    let syntax = symbol(form)?;
    let range = syntax.span.range();
    Some((name, range))
}

fn parameters<'source>(source: &'source str, signature: &List) -> Option<&'source str> {
    let first = signature.args.first()?;
    let (_, name) = identifier(first)?;
    if signature.improper
        && let [_, rest] = signature.args.as_slice()
    {
        let (_, range) = identifier(rest)?;
        return source.get(range);
    }
    source.get(name.end..signature.location.end)
}

fn definition(source: &str, form: &List) -> Option<Definition> {
    let first = form.args.first()?;
    let keyword = symbol(first)?;
    if keyword.ty != TokenType::Define {
        return None;
    }
    let start = keyword.span.start;
    let tail = form.location.end;
    let target = form.args.get(1)?;
    if let Some((name, range)) = identifier(target) {
        return Some(Definition {
            closing: "",
            head: start..range.end,
            name: name.resolve().to_owned(),
            opening: format!("set! {}", name.resolve()),
            tail,
        });
    }
    let ExprKind::List(signature) = target else {
        return None;
    };
    let function = signature.args.first()?;
    let (name, _) = identifier(function)?;
    let arguments = parameters(source, signature)?;
    let list = if arguments.ends_with(')') { "(" } else { "" };
    Some(Definition {
        closing: ")",
        head: start..signature.location.end,
        name: name.resolve().to_owned(),
        opening: format!("set! {} (lambda {list}{arguments}", name.resolve()),
        tail,
    })
}

fn collect(source: &str, forms: &[ExprKind]) -> Vec<Definition> {
    forms
        .iter()
        .flat_map(|form| {
            let ExprKind::List(list) = form else {
                return Vec::new();
            };
            let grouped = list
                .args
                .split_first()
                .filter(|(first, _)| symbol(first).is_some_and(|item| item.ty == TokenType::Begin));
            match grouped {
                Some((_, nested)) => collect(source, nested),
                None => definition(source, list).into_iter().collect(),
            }
        })
        .collect()
}

fn definitions(source: &str) -> Result<Vec<Definition>, ParseError> {
    let forms = Parser::parse_without_lowering(source)?;
    let found = collect(source, &forms);
    Ok(found)
}

pub fn names(source: &str) -> Result<BTreeSet<String>, ParseError> {
    let found = definitions(source)?;
    let unique = found.into_iter().map(|item| item.name).collect();
    Ok(unique)
}

pub fn assignable(source: &str) -> Result<String, ParseError> {
    let assignments = names(source)?
        .into_iter()
        .map(|name| format!("(set! {name} {name})"));
    let original = source.to_owned();
    let lines = iter::once(original).chain(assignments).collect::<Vec<_>>();
    let text = lines.join("\n");
    Ok(text)
}

pub fn assigned(bundled: &str, source: &str) -> Result<String, ParseError> {
    let known = names(bundled)?;
    let mut text = source.to_owned();
    for item in definitions(source)?.into_iter().rev() {
        if known.contains(&item.name) {
            text.insert_str(item.tail, item.closing);
            text.replace_range(item.head, &item.opening);
        }
    }
    Ok(text)
}
