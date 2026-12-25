use super::model;
use crate::jobs;
use crate::tool_log;
use std::sync;
pub fn running_tools(pool: &model::Pool) -> usize {
    pool.entries
        .values()
        .filter(|worker| matches!(worker.state, model::State::Running(_)))
        .map(|worker| worker.tools.running)
        .sum()
}

pub async fn refresh_jobs(pool: &mut model::Pool) {
    for worker in pool.entries.values_mut() {
        let snapshot = jobs::snapshot(&worker.registry).await;
        let operations = jobs::operations(&snapshot);
        drop(snapshot);
        if !sync::Arc::ptr_eq(&worker.tools.jobs, &operations) {
            sync::Arc::make_mut(&mut worker.tools).jobs = operations;
        }
    }
}

pub fn latest(pool: &model::Pool) -> Option<tool_log::Call> {
    let calls = pool.entries.values().filter_map(|worker| {
        let name = worker.name.as_str();
        let agent = Some(name);
        tool_log::latest(&worker.tools, agent)
    });
    tool_log::newest(calls)
}

pub fn view(pool: &model::Pool) -> impl Iterator<Item = tool_log::Snapshot> {
    pool.entries.iter().map(|(id, worker)| {
        let model = &worker.model;
        let tokens = match &worker.state {
            model::State::Running(running) => running.progress.borrow().usage.as_ref().map(|usage|usage.input_tokens).or(worker.tokens),
            model::State::Settled(_) => worker.tokens,
        };
        let (state, settlement) = match &worker.state {
            model::State::Running(running) if running.updates.is_closed() => (serde_json::json!("settling"), None),
            model::State::Running(_) => (serde_json::json!("running"), None),
            model::State::Settled(finished) => (serde_json::json!(finished.destination), Some(&*finished.settlement)),
        };
        let arguments = serde_json::json!({"id":id,"role":worker.name,"model":model,"tokens":tokens,"state":state,"message":worker.assignment});
        tool_log::Snapshot {
            arguments,
            output: worker.output.clone(),
            settlement: serde_json::json!(settlement),
            tools: sync::Arc::clone(&worker.tools),
        }
    })
}
