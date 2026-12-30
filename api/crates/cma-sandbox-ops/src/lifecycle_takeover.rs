//! Retry a lost-incarnation scan after temporary store unavailability.

use crate::lifecycle_readiness_rules::lifecycle_takeover_retry;
use layer2_core::StoreError;
use std::{future::Future, time::Duration};
use tokio::time::{sleep, timeout_at, Instant};

const TAKEOVER_RETRY_BUDGET: Duration = Duration::from_secs(1);

// formal: blocked — Scan port and Tokio deadlines; typed temporary unavailability gates the proved exact retry delays | lifecycle_readiness::takeover_scan_retries_only_temporary_failure
pub async fn scan_with_retry<T, F>(mut scan: impl FnMut() -> F) -> Result<T, StoreError>
where
    F: Future<Output = Result<T, StoreError>>,
{
    let mut failure = match scan().await {
        Ok(value) => return Ok(value),
        Err(error) => error,
    };

    // A membership notification can arrive once for a lost incarnation.
    // Keep its scan alive briefly after a storage failure. Each attempt
    // revalidates the current routing view before reading the store.
    let mut attempt = 0;
    let Some(mut delay_ms) =
        lifecycle_takeover_retry(attempt, matches!(failure, StoreError::Unavailable(_)))
    else {
        return Err(failure);
    };
    let deadline = Instant::now() + TAKEOVER_RETRY_BUDGET;
    loop {
        let delay = Duration::from_millis(delay_ms);
        tracing::debug!(error = %failure, ?delay, "Retrying Agent lifecycle takeover discovery");
        match timeout_at(deadline, async {
            sleep(delay).await;
            scan().await
        })
        .await
        {
            Ok(Err(error)) => failure = error,
            Ok(Ok(value)) => return Ok(value),
            Err(_) => {
                return Err(StoreError::Unavailable(
                    "Agent lifecycle takeover discovery retry deadline elapsed".into(),
                ));
            }
        }
        attempt += 1;
        let Some(next_delay_ms) =
            lifecycle_takeover_retry(attempt, matches!(failure, StoreError::Unavailable(_)))
        else {
            return Err(failure);
        };
        delay_ms = next_delay_ms;
    }
}
