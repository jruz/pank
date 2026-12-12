use pank::chat::Update;
use serde_json::Value;

// Tool rows are tagged at their source. A chat line that looks like a tool
// must never disappear, and changing visibility must never edit model input.
#[derive(Default)]
pub struct Transcript {
    pub hidden: bool,
    pub rows: Vec<Update>,
    pub visible: String,
}

fn render(visible: &mut String, row: &Update, hidden: bool) {
    match row {
        Update::Text(value) => visible.push_str(value),
        Update::Tool(name) => {
            if !hidden {
                visible.push_str("\n[");
                visible.push_str(name);
                visible.push_str("]\n");
            }
        }
    }
}

pub fn append(view: &mut Transcript, row: Update) {
    render(&mut view.visible, &row, view.hidden);
    if let Update::Text(value) = &row
        && let Some(Update::Text(last)) = view.rows.last_mut()
    {
        last.push_str(value);
        return;
    }
    view.rows.push(row);
}

pub fn text(view: &mut Transcript, value: &str) {
    let row = Update::Text(value.to_owned());
    append(view, row);
}

pub fn toggle(view: &mut Transcript) {
    view.hidden = !view.hidden;
    view.visible.clear();
    for row in &view.rows {
        render(&mut view.visible, row, view.hidden);
    }
}

pub fn replay(items: &[Value]) -> Transcript {
    let mut view = Transcript::default();
    for item in items {
        if item.get("type").and_then(Value::as_str) == Some("function_call")
            && let Some(name) = item.get("name").and_then(Value::as_str)
        {
            let row = Update::Tool(name.to_owned());
            append(&mut view, row);
            continue;
        }
        let Some(role) = item.get("role").and_then(Value::as_str) else {
            continue;
        };
        let Some(content) = item.get("content") else {
            continue;
        };
        text(&mut view, role);
        text(&mut view, ": ");
        if let Some(message) = content.as_str() {
            text(&mut view, message);
        }
        if let Some(parts) = content.as_array() {
            for part in parts {
                if let Some(value) = part.get("text").and_then(Value::as_str) {
                    text(&mut view, value);
                }
            }
        }
        text(&mut view, "\n\n");
    }
    view
}
