use super::pool;
use crate::hooks;
use crate::orchestration;
use std::{collections, path, sync};

#[derive(serde::Serialize)]
#[serde(tag = "kind", content = "reason", rename_all = "snake_case")]
enum Failure {
    Notice(&'static str),
    Shutdown(&'static str),
    Task(String),
}

async fn failure(id: usize, failure: Failure) -> Result<Option<String>, pool::Error> {
    let event = serde_json::json!({"id":id,"failure":failure});
    let raw = serde_json::to_string(&event)?;
    hooks::policy(None, crate::runtime::AGENT, "worker-failure", &[&raw])
        .await
        .map_err(pool::Error::Notification)
}

pub async fn reject(
    id: usize,
    policy: &path::Path,
    pending: &mut collections::VecDeque<String>,
    notices: &mut collections::VecDeque<String>,
) -> Result<(), pool::Error> {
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
        match hooks::policy(file, crate::runtime::AGENT, "worker-shutdown", &args).await {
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

pub fn complete(pool: &mut pool::Pool, done: pool::Completion) -> Result<(), pool::Error> {
    let id = done.session.id;
    let reported = if let Some(mut worker) = pool.entries.remove(&id) {
        pool::drain(&mut worker);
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
            (Ok(reply), _, _) if reply.metrics.context_stop => pool::Destination::ContextStop,
            (_, Err(_), _) => pool::Destination::SaveFailed(done.session),
            (Err(_), _, _) | (_, _, Err(_)) => pool::Destination::Failed(done.session),
            (Ok(_), Ok(()), Ok(())) => pool::Destination::Ready(done.session),
        };
        let finished = pool::Finished {
            destination,
            settlement,
        };
        worker.state = pool::State::Settled(finished);
        if resuming {
            worker = pool::resume(&mut pool.tasks, worker);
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
            Ok(_) | Err(pool::Error::NotStarted) => Ok(()),
            Err(error) => Err(error),
        };
        let saved = orchestration::finish(execution, done.save, pool::Error::Multiple);
        orchestration::finish(saved, done.cleanup, pool::Error::Multiple)
    }
}

async fn notify(
    file: path::PathBuf,
    settlement: sync::Arc<pool::Settlement>,
    output: String,
) -> Result<Option<String>, pool::Error> {
    let event = serde_json::json!({"settlement":settlement.as_ref(),"output":output});
    let raw = serde_json::to_string(&event)?;
    let source: Option<&path::Path> = Some(&file);
    let notice = match hooks::policy(source, crate::runtime::AGENT, "worker-notice", &[&raw]).await
    {
        Ok(notice) => notice,
        Err(reason) => {
            let error = Failure::Notice(reason);
            return failure(settlement.id, error).await;
        }
    };
    Ok(notice)
}

fn settle(worker: &pool::Worker, done: &pool::Completion) -> pool::Settlement {
    let resuming = matches!(worker.lifecycle, pool::Lifecycle::Active)
        && matches!((&done.save, &done.cleanup), (Ok(()), Ok(())))
        && !matches!(&done.result, Ok(reply) if reply.metrics.context_stop)
        && crate::chat::waiting(&worker.pending) > 0;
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
            let pending = crate::chat::take_steering(&worker.pending);
            rejected.extend(pending);
            pool::Outcome::ContextStop
        }
        Ok(_) => pool::Outcome::Completed,
        Err(error) => {
            let message = error.to_string();
            pool::Outcome::Failed(message)
        }
    };
    pool::Settlement {
        id: done.session.id,
        role: worker.name.clone(),
        outcome,
        rejected,
        resuming,
        cleanup: report(&done.cleanup),
        save: report(&done.save),
    }
}

fn report<E>(result: &Result<(), E>) -> pool::Report
where
    E: std::error::Error,
{
    match result {
        Ok(()) => pool::Report::Succeeded(()),
        Err(error) => {
            let message = error.to_string();
            pool::Report::Failed(message)
        }
    }
}
