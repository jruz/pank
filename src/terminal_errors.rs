use crate::{listeners::registry, live};

#[derive(Default)]
pub struct Errors {
    messages: Vec<String>,
    summaries: Vec<String>,
}

fn location(line: &str) -> Option<(u32, u32)> {
    let (_, coordinates) = line.split_once(".gleam:")?;
    let mut fields = coordinates.split(':');
    let Ok(row) = fields.next()?.parse() else {
        return None;
    };
    let Ok(column) = fields.next()?.parse() else {
        return None;
    };
    Some((row, column))
}

fn summary(component: &'static str, detail: &str) -> String {
    let mut lines = detail.lines();
    let Some(header) = lines.next() else {
        return format!("{component} error");
    };
    let diagnosis = [
        "Syntax error",
        "Type mismatch",
        "Unknown variable",
        "Unknown module",
        "Unknown module field",
        "Missing import",
        "Duplicate definition",
    ]
    .into_iter()
    .find(|title| header.ends_with(title));
    let mut result = format!("{component} error");
    if let Some(title) = diagnosis {
        result.push_str(": ");
        result.push_str(title);
    }
    let position = location(header).or_else(|| lines.next().and_then(location));
    if let Some((row, column)) = position {
        return format!("{result} at line {row}, column {column}");
    }
    result
}

pub fn add(errors: &mut Errors, component: &'static str, message: Option<String>) {
    if let Some(detail) = message {
        let safe = summary(component, &detail);
        errors.summaries.push(safe);
        errors.messages.push(detail);
    }
}

pub fn collect<I, O>(errors: &mut Errors, name: &'static str, view: &live::View<I, O>) {
    let message = live::error(view, name);
    add(errors, name, message);
}

fn report(mut summaries: Vec<String>) -> String {
    if summaries.is_empty() {
        return "Active errors: none".into();
    }
    summaries.sort();
    summaries.dedup();
    summaries.join("\n")
}

pub fn publish(errors: Errors, view: &registry::View) -> Vec<String> {
    let safe = report(errors.summaries);
    registry::publish_diagnostics(view, safe);
    errors.messages
}
