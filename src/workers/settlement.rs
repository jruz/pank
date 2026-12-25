use super::{execution, model};
use crate::{hooks, modules::Extension, outcome, steering, tool_log};
use std::{collections, path, sync};

#[derive(serde::Serialize)]
#[serde(tag = "kind", content = "reason", rename_all = "snake_case")]
enum Failure {
    Notice(&'static str),
    Shutdown(&'static str),
    Task(String),
}

async fn failure(id: usize, failure: Failure) -> Result<Option<String>, model::Error> {
    let event = serde_json::json!({"id":id,"failure":failure});
    let raw = serde_json::to_string(&event)?;
    hooks::policy(None, Extension::Agent, "worker-failure", &[&raw])
        .await
        .map_err(model::Error::Notification)
}

pub async fn reject(
    id: usize,
    policy: &path::Path,
    pending: &mut collections::VecDeque<String>,
    notices: &mut collections::VecDeque<String>,
) -> Result<(), model::Error> {
    let label = id.to_string();
    let file = Some(policy);
    while !pending.is_empty() {
        let mut bytes = 0;
        let count = pending
            .iter()
            .take_while(|message| {
                bytes += message.len() + 2;
                bytes <= 64_000
            })
            .count()
            .max(1);
        let messages = pending.range(..count).collect::<Vec<_>>();
        let raw = serde_json::to_string(&messages)?;
        let args = [label.as_str(), raw.as_str()];
        match hooks::policy(file, Extension::Agent, "worker-shutdown", &args).await {
            Ok(notice) => notices.extend(notice),
            Err(reason) => {
                let error = Failure::Shutdown(reason);
                let diagnostic = failure(id, error).await;
                notices.extend(diagnostic?);
                notices.push_back(raw);
            }
        }
        pending.drain(..count);
    }
    Ok(())
}

pub fn complete(pool: &mut model::Pool, done: model::Completion) -> Result<(), model::Error> {
    let id = done.session.id;
    let reported = if let Some(mut worker) = pool.entries.remove(&id) {
        model::drain(&mut worker);
        if worker.tools.running > 0 {
            let tools = sync::Arc::make_mut(&mut worker.tools);
            tool_log::cancel(tools, "Cancelled");
        }
        worker.tokens = done.session.history.last_input_tokens.or(worker.tokens);
        let event = settle(&worker, &done);
        let resuming = event.resuming;
        if let Ok(reply) = &done.result {
            worker.output.clone_from(&reply.text);
        } else {
            worker.output.clear();
        }
        let settlement = sync::Arc::new(event);
        let file = worker.policy.clone();
        let policy_event = sync::Arc::clone(&settlement);
        let output = worker.output.clone();
        let notification = notify(file, policy_event, output);
        let policy = tokio::spawn(notification);
        let delivery = Box::pin(async move {
            match policy.await {
                Ok(result) => result,
                Err(error) => {
                    let reason = error.to_string();
                    let task = Failure::Task(reason);
                    failure(id, task).await
                }
            }
        });
        pool.policies.push(delivery);
        let destination = match (&done.result, &done.save, &done.cleanup) {
            (Ok(reply), _, _) if reply.metrics.context_stop => model::Destination::ContextStop,
            (_, Err(_), _) => model::Destination::SaveFailed(done.session),
            (Err(_), _, _) | (_, _, Err(_)) => model::Destination::Failed(done.session),
            (Ok(_), Ok(()), Ok(())) => model::Destination::Ready(done.session),
        };
        let finished = model::Finished {
            destination,
            settlement,
        };
        worker.state = model::State::Settled(finished);
        if resuming {
            worker = execution::resume(&mut pool.tasks, worker);
        }
        pool.entries.insert(id, worker);
        true
    } else {
        false
    };
    if matches!(done.cleanup, Ok(())) && (reported || matches!(done.save, Ok(()))) {
        Ok(())
    } else {
        let execution = match done.result {
            Ok(_) | Err(model::Error::NotStarted) => Ok(()),
            Err(error) => Err(error),
        };
        let saved = outcome::finish(execution, done.save, model::Error::Multiple);
        outcome::finish(saved, done.cleanup, model::Error::Multiple)
    }
}

async fn notify(
    file: path::PathBuf,
    settlement: sync::Arc<model::Settlement>,
    output: String,
) -> Result<Option<String>, model::Error> {
    let event = serde_json::json!({"settlement":settlement.as_ref(),"output":output});
    let raw = serde_json::to_string(&event)?;
    let source: Option<&path::Path> = Some(&file);
    let notice = match hooks::policy(source, Extension::Agent, "worker-notice", &[&raw]).await {
        Ok(notice) => notice,
        Err(reason) => {
            let error = Failure::Notice(reason);
            return failure(settlement.id, error).await;
        }
    };
    Ok(notice)
}

fn settle(worker: &model::Worker, done: &model::Completion) -> model::Settlement {
    let resuming = matches!(worker.lifecycle, model::Lifecycle::Active)
        && matches!((&done.save, &done.cleanup), (Ok(()), Ok(())))
        && !matches!(&done.result, Ok(reply) if reply.metrics.context_stop)
        && steering::waiting(&worker.pending) > 0;
    let mut rejected = Vec::new();
    let outcome = match &done.result {
        Ok(reply) if reply.metrics.context_stop => {
            rejected = done
                .session
                .history
                .history
                .iter()
                .rev()
                .take_while(|item| {
                    item.get("role").and_then(serde_json::Value::as_str) == Some("user")
                })
                .filter_map(|item| item.get("content")?.as_str())
                .map(str::to_owned)
                .collect();
            rejected.reverse();
            let pending = steering::take(&worker.pending);
            rejected.extend(pending);
            model::Outcome::ContextStop
        }
        Ok(_) => model::Outcome::Completed,
        Err(error) => {
            let message = error.to_string();
            model::Outcome::Failed(message)
        }
    };
    model::Settlement {
        id: done.session.id,
        role: worker.name.clone(),
        outcome,
        rejected,
        resuming,
        cleanup: report(&done.cleanup),
        save: report(&done.save),
    }
}

fn report<E>(result: &Result<(), E>) -> model::Report
where
    E: std::error::Error,
{
    match result {
        Ok(()) => model::Report::Succeeded(()),
        Err(error) => {
            let message = error.to_string();
            model::Report::Failed(message)
        }
    }
}
