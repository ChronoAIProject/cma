//! Charge upload buffers against the original two full transfers per route.
use std::time::Duration;
use tokio::sync::{Semaphore, SemaphorePermit};

const FULL: usize = 8;

pub(super) struct TransferBudget {
    slots: Semaphore,
    waiters: Semaphore,
}

impl TransferBudget {
    pub(super) fn new() -> Self {
        Self {
            slots: Semaphore::new(2 * FULL),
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
        let units = (size * FULL).div_ceil(max).max(1) as u32;
        self.reserve(units).await
    }

    pub(super) async fn operation(&self) -> Option<SemaphorePermit<'_>> {
        self.reserve(1).await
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
            let _held = budget.acquire(Some(MAX / FULL), MAX).await.unwrap();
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
}
