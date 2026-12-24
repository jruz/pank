use super::pool;
use crate::jobs;
use crate::tool_log;
use std::sync;
pub fn running_tools(pool: &pool::Pool) -> usize {
    pool.entries
        .values()
        .filter(|worker| matches!(worker.state, pool::State::Running(_)))
        .map(|worker| worker.tools.running)
        .sum()
}

pub async fn refresh_jobs(pool: &mut pool::Pool) {
    for worker in pool.entries.values_mut() {
        let snapshot = jobs::snapshot(&worker.registry).await;
        let outcomes = jobs::outcomes(&snapshot);
        drop(snapshot);
        if worker.tools.jobs != outcomes {
            sync::Arc::make_mut(&mut worker.tools).jobs = outcomes;
        }
    }
}

pub fn view(pool: &pool::Pool) -> impl Iterator<Item = tool_log::Snapshot> {
    pool.entries.iter().map(|(id, worker)| {
        let model = &worker.model;
        let tokens = match &worker.state {
            pool::State::Running(running) => running.progress.borrow().usage.as_ref().map(|usage|usage.input_tokens).or(worker.tokens),
            pool::State::Settled(_) => worker.tokens,
        };
        let (state, settlement) = match &worker.state {
            pool::State::Running(running) if running.updates.is_closed() => (serde_json::json!("settling"), None),
            pool::State::Running(_) => (serde_json::json!("running"), None),
            pool::State::Settled(finished) => (serde_json::json!(finished.destination), Some(&*finished.settlement)),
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
