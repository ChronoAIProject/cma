//! Pacing for profile publication retries.

use std::time::Duration;

use crate::rules::{profile_retry_pause, ProfileRetryPause};

/// Paces a retry of initial publication after a confirmed-uncommitted
/// conflict. The competing initial publisher holds the same unpublished row
/// until it commits; the pause lets that commit land, so the retry reconciles
/// its revision one instead of exhausting the budget. Ordinary publication
/// keeps yielding.
// formal: core — Execute the verified pacing decision with Tokio sleep and yield. | rules::profile_retry_pause
pub async fn retry_pause(attempt: usize, initial: bool) {
    match profile_retry_pause(attempt, initial) {
        ProfileRetryPause::Immediate => {}
        ProfileRetryPause::Yield => tokio::task::yield_now().await,
        ProfileRetryPause::SleepMillis(millis) => {
            tokio::time::sleep(Duration::from_millis(millis)).await
        }
    }
}
