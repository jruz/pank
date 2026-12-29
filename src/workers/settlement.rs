use super::{execution, model};
use crate::{chat, events, outcome, steering, tool_log, tool_policy};
use pank_gleam::contracts::tools::Event;
use std::{collections, path, sync};

#[derive(serde::Serialize)]
#[serde(tag = "kind", content = "reason", rename_all = "snake_case")]
enum Failure {
    Notice(String),
    Shutdown(String),
    Task(String),
}

async fn failure(id: &str, failure: Failure) -> Result<Option<String>, model::Error> {
    let event = serde_json::json!({"id":id,"failure":failure});
    let input = Event::WorkerFailure(event);
    tool_policy::request(None, input)
        .await
        .map_err(model::Error::Notification)
}

pub async fn reject(
    retired: &mut model::Retired,
    notices: &mut collections::VecDeque<String>,
) -> Result<(), model::Error> {
    let policy = retired.policy.as_path();
    let file = Some(policy);
    let pending = &mut retired.messages;
    let id = retired.session.as_str();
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
        let input = Event::WorkerShutdown {
            id: id.to_owned(),
            role: retired.role.clone(),
            messages: serde_json::to_value(messages)?,
        };
        match tool_policy::request::<Option<String>>(file, input).await {
            Ok(notice) => notices.extend(notice),
            Err(reason) => {
                let message = reason.to_string();
                let error = Failure::Shutdown(message);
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
        if tool_log::running(&worker.tools) > 0 {
            let tools = sync::Arc::make_mut(&mut worker.tools);
            tool_log::cancel(tools, "Cancelled");
        }
        let event = settle(&worker, &done);
        let resuming = event.resuming;
        if let Ok(reply) = &done.result {
            worker.tokens = reply
                .metrics
                .usage
                .as_ref()
                .and_then(crate::requests::input);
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
        let session = worker.session.clone();
        let delivery = Box::pin(async move {
            match policy.await {
                Ok(result) => result,
                Err(error) => {
                    let reason = error.to_string();
                    let task = Failure::Task(reason);
                    failure(&session, task).await
                }
            }
        });
        pool.policies.push(delivery);
        let destination = match (&done.result, &done.save, &done.cleanup) {
            (_, Err(_), _) => model::Destination::SaveFailed(done.session),
            (Err(_), _, _) | (_, _, Err(_)) => model::Destination::Failed(done.session),
            (Ok(_), Ok(()), Ok(())) => model::Destination::Ready(done.session),
        };
        let worker_state = match (&done.result, &done.save, &done.cleanup) {
            (
                Err(model::Error::Execution(chat::Error::Cancelled | chat::Error::Interrupted)),
                _,
                _,
            ) => events::WorkerState::Cancelled,
            (Err(_), _, _) | (_, Err(_), _) | (_, _, Err(_)) => events::WorkerState::Failed,
            (Ok(_), Ok(()), Ok(())) => events::WorkerState::Completed,
        };
        let worker_session = worker.session.clone();
        let worker_role = worker.name.clone();
        let finished = model::Finished {
            destination,
            settlement,
        };
        worker.state = model::State::Settled(finished);
        if resuming {
            worker = execution::resume(&mut pool.tasks, worker);
        }
        answer_waiters(&mut worker);
        pool.entries.insert(id, worker);
        model::notify(pool, &worker_session, &worker_role, worker_state);
        if resuming {
            model::notify(
                pool,
                &worker_session,
                &worker_role,
                events::WorkerState::Resumed,
            );
        }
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

pub fn answer_waiters(worker: &mut model::Worker) {
    let model::State::Settled(finished) = &worker.state else {
        return;
    };
    let outcome = match finished.destination {
        model::Destination::Ready(_) => "completed",
        model::Destination::Failed(_) => "failed",
        model::Destination::SaveFailed(_) => "save failed",
    };
    for reply in worker.waiters.drain(..) {
        let text = outcome.to_owned();
        let result = Ok(text);
        let delivery = reply.send(result);
        drop(delivery);
    }
}

async fn notify(
    file: path::PathBuf,
    settlement: sync::Arc<model::Settlement>,
    output: String,
) -> Result<Option<String>, model::Error> {
    let event = serde_json::json!({"settlement":settlement.as_ref(),"output":output});
    let input = Event::WorkerNotice(event);
    let source: Option<&path::Path> = Some(&file);
    let notice = match tool_policy::request(source, input).await {
        Ok(notice) => notice,
        Err(reason) => {
            let message = reason.to_string();
            let error = Failure::Notice(message);
            return failure(&settlement.id, error).await;
        }
    };
    Ok(notice)
}

fn settle(worker: &model::Worker, done: &model::Completion) -> model::Settlement {
    let resuming = matches!(worker.lifecycle, model::Lifecycle::Active)
        && matches!((&done.save, &done.cleanup), (Ok(()), Ok(())))
        && steering::waiting(&worker.pending) > 0;
    let (outcome, revision) = match &done.result {
        Ok(reply) => (model::Outcome::Completed, reply.revision.clone()),
        Err(error) => {
            let message = error.to_string();
            (model::Outcome::Failed(message), None)
        }
    };
    model::Settlement {
        id: worker.session.clone(),
        role: worker.name.clone(),
        outcome,
        resuming,
        revision,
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
