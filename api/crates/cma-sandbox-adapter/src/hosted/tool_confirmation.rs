//! Keep a completed native open alive while its exact durable confirmation retries.
use std::future::Future;
use std::time::Duration;

use super::tool_confirmation_policy::{tool_confirmation_delay_ms, tool_confirmation_retry};

pub const ATTEMPTS: usize = 3;
pub const ATTEMPT_DEADLINE: Duration = Duration::from_secs(5);
pub const TOTAL_DEADLINE: Duration = Duration::from_secs(15);

/// Retry only the original confirmation. The source must revalidate authority
/// and accept an exact already-committed receipt after an ambiguous response.
/// No native open, descriptor resolution, prompt or publication belongs here.
// formal: blocked — Poll the original confirmation and keep its exact result. | Tokio timeout and sleep | Pass the actual refusal class and attempt into tool_confirmation_retry and apply the verified backoff. | tool_confirmation::changed_authority_after_a_lost_reply_is_returned
pub async fn confirm<F, Fut, E>(
    mut operation: F,
    temporarily_unavailable: impl Fn(&E) -> bool,
    timed_out: impl Fn() -> E,
) -> Result<(), E>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<(), E>>,
{
    tokio::time::timeout(TOTAL_DEADLINE, async {
        for attempt in 0..ATTEMPTS {
            if let Some(delay) = tool_confirmation_delay_ms(attempt) {
                tokio::time::sleep(Duration::from_millis(delay)).await;
            }
            let result = tokio::time::timeout(ATTEMPT_DEADLINE, operation())
                .await
                .unwrap_or_else(|_| Err(timed_out()));
            match result {
                Err(ref error) if tool_confirmation_retry(attempt, temporarily_unavailable(error)) => {
                    tracing::warn!(
                        attempt = attempt + 1,
                        "Retrying completed Agent tool confirmation"
                    );
                }
                other => return other,
            }
        }
        unreachable!("the last confirmation result is returned")
    })
    .await
    .unwrap_or_else(|_| Err(timed_out()))
}
