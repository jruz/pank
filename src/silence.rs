use futures_util::{Stream, stream};
use std::time::Duration;

#[derive(Debug, thiserror::Error)]
#[error("Request timed out: the provider sent nothing for {} seconds", .0.as_secs())]
pub struct Exceeded(Duration, #[source] tokio::time::error::Elapsed);

pub async fn watch<Task, T, Error>(limit: Option<Duration>, task: Task) -> Result<T, Error>
where
    Error: From<Exceeded>,
    Task: Future<Output = Result<T, Error>>,
{
    let Some(duration) = limit else {
        return task.await;
    };
    tokio::time::timeout(duration, task)
        .await
        .map_err(|elapsed| Exceeded(duration, elapsed))?
}

pub fn chunks<Error>(
    reply: reqwest::Response,
    limit: Option<Duration>,
) -> impl Stream<Item = Result<Vec<u8>, Error>>
where
    Error: From<Exceeded> + From<reqwest::Error>,
{
    stream::try_unfold(reply, move |mut pending| async move {
        let reading = async { pending.chunk().await.map_err(Error::from) };
        let received = watch(limit, reading).await?;
        let next = received.map(|bytes| (bytes.to_vec(), pending));
        Ok(next)
    })
}
