use pank::chat::Update;
use serde_json::Value;

#[derive(Default)]
pub struct Transcript {
    pub hidden: bool,
    pub rows: Vec<Row>,
    pub tools: crate::modal::History,
}

#[derive(Clone)]
pub enum Row {
    Assistant(String),
    Notice(String),
    Tool(String),
    User(String),
}

pub fn append(view: &mut Transcript, row: Update) {
    match row {
        Update::Text(value) => {
            if let Some(Row::Assistant(last)) = view.rows.last_mut() {
                last.push_str(&value);
            } else {
                let assistant = Row::Assistant(value);
                view.rows.push(assistant);
            }
        }
        Update::Tool(value) => {
            let tool = Row::Tool(value.clone());
            view.rows.push(tool);
            crate::modal::label(&mut view.tools, value);
        }
        Update::Started { arguments, name } => {
            crate::modal::start(&mut view.tools, name, arguments);
        }
        Update::Finished(value) => crate::modal::finish(&mut view.tools, value),
    }
}

pub fn text(view: &mut Transcript, value: &str) {
    if let Some(Row::Notice(last)) = view.rows.last_mut() {
        last.push_str(value);
    } else {
        let owned = value.to_owned();
        let notice = Row::Notice(owned);
        view.rows.push(notice);
    }
}

pub fn user(view: &mut Transcript, value: &str) {
    let owned = value.to_owned();
    let row = Row::User(owned);
    view.rows.push(row);
}

pub fn toggle(view: &mut Transcript) {
    view.hidden = !view.hidden;
}

fn message(content: &Value) -> String {
    if let Some(value) = content.as_str() {
        return value.to_owned();
    }
    content
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|part| part.get("text")?.as_str())
        .collect()
}

pub fn replay(items: &[Value]) -> Transcript {
    let mut view = Transcript::default();
    for item in items {
        if item.get("type").and_then(Value::as_str) == Some("function_call")
            && let Some(name) = item.get("name").and_then(Value::as_str)
        {
            let owned = name.to_owned();
            let row = Row::Tool(owned);
            view.rows.push(row);
            continue;
        }
        let Some(role) = item.get("role").and_then(Value::as_str) else {
            continue;
        };
        let Some(content) = item.get("content") else {
            continue;
        };
        let value = message(content);
        let row = match role {
            "assistant" => Row::Assistant(value),
            "user" => Row::User(value),
            _ => Row::Notice(format!("{role}: {value}\n")),
        };
        view.rows.push(row);
    }
    view
}
