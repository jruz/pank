use super::editor::{list, parts};
use crate::run::Value;
use serde::{Deserialize, Serialize};

#[derive(Clone, Default, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Modal {
    pub title: String,
    pub separator: String,
    pub tabs: Vec<(String, bool)>,
    pub controls: Vec<(String, String)>,
}

fn tab(value: &Value) -> Result<(String, bool), String> {
    let (_, [Value::Text(label), Value::Boolean(active)]) = parts(value)? else {
        let reason = "Invalid modal tab".to_owned();
        return Err(reason);
    };
    Ok((label.to_string(), *active))
}

fn hint(value: &Value) -> Result<(String, String), String> {
    let (_, [Value::Text(key), Value::Text(label)]) = parts(value)? else {
        let reason = "Invalid modal shortcut".to_owned();
        return Err(reason);
    };
    Ok((key.to_string(), label.to_string()))
}

pub(super) fn decode(value: &Value) -> Result<Modal, String> {
    let (_, [Value::Text(title), Value::Text(separator), tabs, controls]) = parts(value)? else {
        let reason = "Invalid modal".to_owned();
        return Err(reason);
    };
    let tabs = list(tabs, tab)?;
    let controls = list(controls, hint)?;
    Ok(Modal {
        title: title.trim().to_owned(),
        separator: separator.to_string(),
        tabs,
        controls,
    })
}
