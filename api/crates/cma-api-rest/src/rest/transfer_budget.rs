//! Charge upload buffers against the original two full transfers per route.
use std::time::Duration;
use tokio::sync::{Semaphore, SemaphorePermit};

// One common scale for two full bodies, 100 small uploads or 16 file operations.
// Round every known length up so their sum never exceeds the two-body budget.
const UNITS: usize = 400;
const FULL: usize = UNITS / 2;
const MIN_UPLOAD: usize = UNITS / 100;
const OPERATION: usize = UNITS / 16;

pub(super) struct TransferBudget {
    slots: Semaphore,
    waiters: Semaphore,
}

impl TransferBudget {
    pub(super) fn new() -> Self {
        Self {
            slots: Semaphore::new(UNITS),
            waiters: Semaphore::new(128),
        }
    }

    // The caller must enforce the charged upper bound when reading the body.
    // Unknown sizes cost one complete transfer. Even empty inputs cost a slot.
    pub(super) async fn acquire(
        &self,
        size: Option<usize>,
        max: usize,
    ) -> Option<SemaphorePermit<'_>> {
        let size = size.unwrap_or(max).min(max);
        let units = (size as u64 * FULL as u64).div_ceil(max as u64) as usize;
        self.reserve(units.max(MIN_UPLOAD) as u32).await
    }

    pub(super) async fn operation(&self) -> Option<SemaphorePermit<'_>> {
        self.reserve(OPERATION as u32).await
    }

    async fn reserve(&self, units: u32) -> Option<SemaphorePermit<'_>> {
        if let Ok(permit) = self.slots.try_acquire_many(units) {
            return Some(permit);
        }
        let _waiting = self.waiters.try_acquire().ok()?;
        tokio::time::timeout(Duration::from_secs(2), self.slots.acquire_many(units))
            .await
            .ok()?
            .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer2_core::sandbox::agent_attachments::MAX_ATTACHMENT_BYTES as MAX;

    #[tokio::test(start_paused = true)]
    async fn one_hundred_short_uploads_finish_within_two_full_body_reservations() {
        let budget = TransferBudget::new();
        let started = tokio::time::Instant::now();
        futures_util::future::join_all((0..100).map(|_| async {
            let _held = budget.acquire(Some(MAX / 8), MAX).await.unwrap();
            tokio::time::sleep(Duration::from_millis(250)).await;
        }))
        .await;
        assert_eq!(started.elapsed(), Duration::from_millis(1750));
        assert_eq!(budget.slots.available_permits(), 2 * FULL);
        let first = budget.acquire(None, MAX).await.unwrap();
        let second = budget.acquire(Some(MAX), MAX).await.unwrap();
        assert_eq!(budget.slots.available_permits(), 0);
        let mut pending = Box::pin(budget.acquire(Some(1), MAX));
        assert!(futures_util::poll!(&mut pending).is_pending());
        drop(pending);
        assert_eq!(budget.waiters.available_permits(), 128);
        assert!(budget.acquire(Some(0), MAX).await.is_none());
        drop((first, second));
        assert_eq!(budget.slots.available_permits(), 2 * FULL);
    }

    #[tokio::test(start_paused = true)]
    async fn a_hundred_small_uploads_can_start_together_without_a_retry() {
        let budget = TransferBudget::new();
        let started = tokio::time::Instant::now();
        let held =
            futures_util::future::join_all((0..100).map(|_| budget.acquire(Some(MAX / 50), MAX)))
                .await;
        assert!(held.iter().all(Option::is_some));
        assert_eq!(budget.slots.available_permits(), 0);
        assert_eq!(started.elapsed(), Duration::ZERO);
        assert!(budget.acquire(Some(0), MAX).await.is_none());
        assert_eq!(started.elapsed(), Duration::from_secs(2));
        drop(held);
        assert_eq!(budget.slots.available_permits(), UNITS);
    }

    #[tokio::test(start_paused = true)]
    async fn mixed_lengths_round_up_and_file_operations_keep_their_own_limit() {
        let budget = TransferBudget::new();
        let full = budget.acquire(None, MAX).await.unwrap();
        let other = budget.acquire(Some(MAX - 1), MAX).await.unwrap();
        assert_eq!(budget.slots.available_permits(), 0);
        drop(other);
        let large = budget.acquire(Some(MAX / 2 + 1), MAX).await.unwrap();
        assert!(budget.acquire(Some(MAX / 2), MAX).await.is_none());
        drop((full, large));
        let ops = futures_util::future::join_all((0..16).map(|_| budget.operation())).await;
        assert!(ops.iter().all(Option::is_some));
        assert!(budget.operation().await.is_none());
    }
}
