use super::model;
use crate::jobs;
use crate::tool_log;
use pank_gleam::contracts::chat;
use std::sync;
pub fn running_tools(pool: &model::Pool) -> usize {
    pool.entries
        .values()
        .filter(|worker| matches!(worker.state, model::State::Running(_)))
        .map(|worker| tool_log::running(&worker.tools))
        .sum()
}

pub async fn refresh_jobs(pool: &mut model::Pool) {
    for worker in pool.entries.values_mut() {
        let snapshot = jobs::snapshot(&worker.registry).await;
        let operations = jobs::operations(&snapshot);
        drop(snapshot);
        tool_log::refresh_worker(&mut worker.tools, operations);
    }
}

pub fn calls(pool: &model::Pool) -> Vec<tool_log::Worker> {
    pool.entries
        .values()
        .map(|worker| tool_log::Worker {
            agent: worker.name.clone(),
            history: sync::Arc::clone(&worker.tools),
            delay: match worker.state {
                model::State::Running(_) => worker.delay.clone(),
                model::State::Settled(_) => None,
            },
        })
        .collect()
}

fn input(worker: &model::Worker) -> Option<u32> {
    let model::State::Running(running) = &worker.state else {
        return worker.tokens;
    };
    let progress = running.progress.borrow();
    if progress.cache.is_empty() {
        return worker.tokens;
    }
    progress.usage.as_ref().and_then(crate::requests::input)
}

fn report_error(report: &model::Report) -> Option<String> {
    match report {
        model::Report::Failed(reason) => {
            let text = reason.clone();
            Some(text)
        }
        model::Report::Succeeded(()) => None,
    }
}

pub fn view(pool: &model::Pool) -> impl Iterator<Item = tool_log::Snapshot> {
    pool.entries.iter().map(|(id, worker)| {
        let tokens = input(worker);
        let (state, settlement, revision) = match &worker.state {
            model::State::Running(running) if running.updates.is_closed() => {
                (chat::WorkerState::Settling, None, None)
            }
            model::State::Running(_) => (chat::WorkerState::Running, None, None),
            model::State::Settled(finished) => {
                let state = match finished.destination {
                    model::Destination::Failed(_) => chat::WorkerState::Failed,
                    model::Destination::Ready(_) => chat::WorkerState::Ready,
                    model::Destination::SaveFailed(_) => chat::WorkerState::SaveFailed,
                };
                let error = match &finished.settlement.outcome {
                    model::Outcome::Completed => None,
                    model::Outcome::Failed(reason) => {
                        let text = reason.clone();
                        Some(text)
                    }
                };
                let info = chat::WorkerSettlement {
                    error,
                    save_error: report_error(&finished.settlement.save),
                    cleanup_error: report_error(&finished.settlement.cleanup),
                    rejected: Vec::new(),
                };
                let revision = finished.settlement.revision.clone();
                (state, Some(info), revision)
            }
        };
        let cwd = jobs::workspace(&worker.registry).map(|path| path.display().to_string());
        let session = worker.session.clone();
        tool_log::Snapshot {
            cwd,
            id: id.to_string(),
            message: worker.assignment.clone(),
            model: worker.model.clone(),
            output: worker.output.clone(),
            revision,
            role: worker.name.clone(),
            session: Some(session),
            settlement,
            state,
            tokens,
            tools: sync::Arc::clone(&worker.tools),
            window: worker.window,
        }
    })
}
