use crate::command_output::{self, Error, Log};
use regex::Regex;
use std::collections::VecDeque;

#[derive(serde::Deserialize)]
pub struct Rules {
    context: usize,
    diagnostics: String,
    passed: String,
    totals: String,
}

fn excerpt(result: &mut String, number: usize, line: &str, offset: usize) {
    let prefix = format!("{number}: ");
    result.push_str(&prefix);
    let start = offset.saturating_sub(100);
    let boundary = line.floor_char_boundary(start);
    if let Some(text) = line.get(boundary..) {
        let preview = text.trim_end_matches(['\r', '\n']).chars().take(280);
        result.extend(preview);
    }
    result.push('\n');
}

fn collect(log: &Log, rules: &Rules) -> Result<String, Error> {
    let diagnostics = Regex::new(&rules.diagnostics)?;
    let totals = Regex::new(&rules.totals)?;
    let success = Regex::new(&rules.passed)?;
    let mut passed = 0_usize;
    let mut through = 0;
    let mut errors = String::new();
    let mut counts = String::new();
    let mut head = String::new();
    let mut tail = VecDeque::new();
    let mut size = 0_usize;
    command_output::scan(log, true, |piece| {
        let line = piece.text;
        let number = piece.position.line + 1;
        for ch in line.chars() {
            size += 1;
            if size <= 2048 {
                head.push(ch);
            }
            if tail.len() == 512 {
                tail.pop_front();
            }
            tail.push_back(ch);
        }
        let line = line.trim_end_matches(['\r', '\n']);
        if success.is_match(line) {
            passed += 1;
        }
        if counts.len() < 640
            && let Some(hit) = totals.find(line)
        {
            let offset = hit.start();
            excerpt(&mut counts, number, line, offset);
        }
        if errors.len() < 3200 {
            match diagnostics.find(line) {
                Some(hit) => {
                    through = number.saturating_add(rules.context);
                    let offset = hit.start();
                    excerpt(&mut errors, number, line, offset);
                }
                None if number <= through => excerpt(&mut errors, number, line, 0),
                None => {}
            }
        }
        true
    })?;
    let end = tail.into_iter().collect::<String>();
    let gap = command_output::gap(log);
    let preview: String = head.chars().take(300).collect();
    let data = serde_json::json!({"preview":preview,"size":size,"head":head,"tail":end,"errors":errors,"passed":passed,"counts":counts,"gap":gap});
    let serialized = data.to_string();
    Ok(serialized)
}

pub async fn sample(log: Log, rules: Rules) -> Result<String, Error> {
    tokio::task::spawn_blocking(move || collect(&log, &rules)).await?
}
