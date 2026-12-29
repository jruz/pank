use super::model;
use crate::tool_policy;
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

pub fn delivery(
    worker: &model::Worker,
    settlement: sync::Arc<model::Settlement>,
) -> model::Notification {
    let file = worker.policy.clone();
    let output = worker.output.clone();
    let notification = notify(file, settlement, output);
    let policy = tokio::spawn(notification);
    let session = worker.session.clone();
    Box::pin(async move {
        match policy.await {
            Ok(result) => result,
            Err(error) => {
                let reason = error.to_string();
                let task = Failure::Task(reason);
                failure(&session, task).await
            }
        }
    })
}

pub fn answer_waiters(worker: &mut model::Worker) {
    let model::State::Settled(finished) = &worker.state else {
        return;
    };
    let outcome = match finished.destination {
        model::Destination::Ready => "completed",
        model::Destination::Failed => "failed",
        model::Destination::SaveFailed => "save failed",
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

pub fn settle(
    worker: &model::Worker,
    done: &model::TurnResult,
    resuming: bool,
) -> model::Settlement {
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
