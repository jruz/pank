use super::pool;
use crate::hooks;
use crate::orchestration;
use std::{collections, path, sync};

pub async fn reject(
    id: usize,
    messages: collections::VecDeque<String>,
    notices: &mut collections::VecDeque<String>,
) -> Result<(), pool::Error> {
    let raw = serde_json::to_string(&messages)?;
    let id = id.to_string();
    let args = [id.as_str(), raw.as_str()];
    match hooks::policy(None, crate::runtime::AGENT, "worker-shutdown", &args).await {
        Ok(notice) => notices.extend(notice),
        Err(reason) => {
            let error = pool::Error::ShutdownPolicy(reason);
            return Err(error);
        }
    }
    Ok(())
}

pub fn complete(pool: &mut pool::Pool, done: pool::Completion) -> Result<(), pool::Error> {
    let id = done.session.id;
    let reported = if let Some(worker) = pool.entries.get_mut(&id) {
        pool::drain(worker);
        worker.tokens = done.session.history.last_input_tokens.or(worker.tokens);
        let event = settle(worker, &done);
        if let Ok(reply) = &done.result {
            worker.output.clone_from(&reply.text);
        } else {
            worker.output.clear();
        }
        let settlement = sync::Arc::new(event);
        let file = done.session.launch.handlers.with_file_name("agent.scm");
        let policy_event = sync::Arc::clone(&settlement);
        let output = worker.output.clone();
        let notification = notify(file, policy_event, output);
        let policy = tokio::spawn(notification);
        let delivery = Box::pin(async move {
            let notice = match policy.await {
                Ok(result) => result,
                Err(error) => {
                    let failure = pool::Error::Join(error);
                    Err(failure)
                }
            };
            pool::Delivery { id, notice }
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
        worker.state = pool::State::Settling(finished);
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
            let error = pool::Error::Policy(reason);
            return Err(error);
        }
    };
    Ok(notice)
}

pub fn deliver(pool: &mut pool::Pool, pool::Delivery { id, notice }: pool::Delivery) {
    if let Some(mut worker) = pool.entries.remove(&id) {
        if let pool::State::Settling(finished) = worker.state {
            let retry = !worker.pending.is_empty()
                && matches!(finished.settlement.save, pool::Report::Succeeded(()))
                && matches!(finished.settlement.cleanup, pool::Report::Succeeded(()));
            worker.state = pool::State::Settled(finished);
            if retry {
                worker = pool::resume(&mut pool.tasks, worker);
            }
        }
        pool.entries.insert(id, worker);
    }
    match notice {
        Ok(message) => pool.notices.extend(message),
        Err(error) => {
            let diagnostic = format!("Subagent {id}: {error}");
            pool.notices.push_back(diagnostic);
        }
    }
}

fn settle(worker: &mut pool::Worker, done: &pool::Completion) -> pool::Settlement {
    let resuming = matches!((&done.save, &done.cleanup), (Ok(()), Ok(())))
        && !matches!(&done.result, Ok(reply) if reply.metrics.context_stop)
        && !worker.pending.is_empty();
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
            let pending = worker.pending.drain(..);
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
