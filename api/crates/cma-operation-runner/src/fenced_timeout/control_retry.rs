use std::future::Future;

use super::{Confirmed, Outcome};

// formal: core — Forward the exact Store read and write values and errors in order, then resolve the retry result using the existing confirmation rule. | fenced_timeout::driver::Confirmed::resolve
pub async fn publish_control_retry<Tail, Error>(
    read_tail: impl Future<Output = Result<Option<Tail>, Error>>,
    write_retry: impl AsyncFnOnce(Option<Tail>) -> Result<Confirmed<()>, Error>,
) -> Result<Outcome, Error> {
    let tail = read_tail.await?;
    Ok(write_retry(tail).await?.resolve(Outcome::RetryScheduled))
}
