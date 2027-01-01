use std::num::NonZeroU32;

#[derive(Clone, Debug)]
pub struct Phase(String);

#[derive(serde::Serialize)]
struct Progress<'plan> {
    checked: usize,
    id: &'plan str,
    major: u32,
    remaining: usize,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Expected a PLAN.md phase like 2 or 2.2: {0}")]
    Component(#[from] std::num::ParseIntError),
    #[error("Expected a PLAN.md phase like 2 or 2.2")]
    Invalid,
    #[error("Expected exactly one '## Phase {0}: ...' section in PLAN.md")]
    Section(String),
}

fn component(value: &str) -> Result<u32, Error> {
    if value.starts_with(['+', '0']) {
        return Err(Error::Invalid);
    }
    let number = value.parse::<NonZeroU32>()?.get();
    Ok(number)
}

pub fn parse(value: &str) -> Result<Phase, Error> {
    if let Some((parent, child)) = value.split_once('.') {
        component(parent)?;
        component(child)?;
    } else {
        component(value)?;
    }
    let label = value.to_owned();
    let phase = Phase(label);
    Ok(phase)
}

pub fn section(plan: &str, phase: Phase) -> Result<String, Error> {
    let prefix = format!("## Phase {}:", phase.0);
    let missing = Error::Section(phase.0);
    let mut lines = plan.lines();
    let Some(title) = lines.find(|line| line.starts_with(&prefix)) else {
        return Err(missing);
    };
    if lines.clone().any(|line| line.starts_with(&prefix)) {
        return Err(missing);
    }
    let content = lines.take_while(|line| !line.starts_with("## ") && !line.starts_with("# "));
    let scope = std::iter::once(title)
        .chain(content)
        .collect::<Vec<_>>()
        .join("\n");
    let trimmed = scope.trim_end().to_owned();
    Ok(trimmed)
}

pub fn progress(plan: &str) -> Result<serde_json::Value, Error> {
    let mut phases = Vec::new();
    let mut blocked = false;
    let mut lines = plan.lines().peekable();
    let mut previous = (0_u32, 0_u32);
    while let Some(line) = lines.next() {
        let Some(title) = line.strip_prefix("## ") else {
            continue;
        };
        let mut body = std::iter::from_fn(|| {
            lines.next_if(|item| !item.starts_with("## ") && !item.starts_with("# "))
        });
        if title.trim() == "Blocker" {
            blocked |= body.any(|item| !item.trim().is_empty());
            continue;
        }
        let Some(heading) = title.strip_prefix("Phase ") else {
            continue;
        };
        let (id, _) = heading.split_once(':').ok_or(Error::Invalid)?;
        let (major, minor) = match id.split_once('.') {
            Some((group, part)) => (component(group)?, component(part)?),
            None => (component(id)?, 0),
        };
        let sibling =
            major == previous.0 && previous.1 > 0 && previous.1.checked_add(1) == Some(minor);
        let next = previous.0.checked_add(1) == Some(major) && minor <= 1;
        if !sibling && !next {
            return Err(Error::Invalid);
        }
        previous = (major, minor);
        let mut row = Progress {
            id,
            major,
            checked: 0,
            remaining: 0,
        };
        for item in body.map(str::trim_start) {
            if item.starts_with("- [ ]") {
                row.remaining += 1;
            }
            if item.starts_with("- [x]") || item.starts_with("- [X]") {
                row.checked += 1;
            }
        }
        phases.push(row);
    }
    let facts = serde_json::json!({"phases":phases,"blocked":blocked});
    Ok(facts)
}

#[must_use]
pub fn label(phase: Phase) -> String {
    phase.0
}

#[cfg(test)]
mod tests {
    #[test]
    fn phase_facts_cover_acceptance_and_parallel_work() {
        let plan = "## Phase 1: Setup\n- [x] Done\n### Acceptance Criteria\n- [ ] Verify\n## Phase 2.1: First\n- [ ] Work\n## Phase 2.2: Next\n- [x] Done\n## Blocker\nNeeds approval";
        let facts = super::progress(plan);
        let expected = serde_json::json!({"blocked":true,"phases":[{"id":"1","major":1_u32,"checked":1_usize,"remaining":1_usize},{"id":"2.1","major":2_u32,"checked":0_usize,"remaining":1_usize},{"id":"2.2","major":2_u32,"checked":1_usize,"remaining":0_usize}]});
        assert!(matches!(facts,Ok(value) if value == expected));
        assert!(matches!(
            super::progress("## Phase 2: Missing first"),
            Err(super::Error::Invalid)
        ));
    }
}
