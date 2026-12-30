//! Pacing for profile publication retries.

/// Paces a retry of initial publication after a confirmed-uncommitted
/// conflict. The competing initial publisher holds the same unpublished row
/// until it commits; the pause lets that commit land, so the retry reconciles
/// its revision one instead of exhausting the budget. Ordinary publication
/// keeps yielding.
pub(in crate::store) async fn retry_pause(attempt: usize, initial: bool) {
    if attempt == 0 {
        return;
    }
    if initial {
        let shift = u32::try_from(attempt - 1).unwrap_or(u32::MAX).min(4);
        tokio::time::sleep(std::time::Duration::from_millis(10 << shift)).await;
    } else {
        tokio::task::yield_now().await;
    }
}

#[cfg(test)]
#[path = "retry_pause_tests.rs"]
mod retry_pause_tests;
