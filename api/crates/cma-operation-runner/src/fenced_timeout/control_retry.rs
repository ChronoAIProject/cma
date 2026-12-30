use std::future::Future;

use super::{Confirmed, Outcome};

// formal: blocked — The async Store future reads the history tail before the write callback can use it. Confirmed::resolve keeps the guarded outcome. | fenced_timeout::control_retry::retry_write_waits_for_the_exact_history_tail
pub async fn publish_control_retry<Tail, Error>(
    read_tail: impl Future<Output = Result<Option<Tail>, Error>>,
    write_retry: impl AsyncFnOnce(Option<Tail>) -> Result<Confirmed<()>, Error>,
) -> Result<Outcome, Error> {
    let tail = read_tail.await?;
    Ok(write_retry(tail).await?.resolve(Outcome::RetryScheduled))
}
