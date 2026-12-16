//! Process-wide protection for anonymous public Trigger reads.

use std::{num::NonZeroU32, sync::Arc};

use governor::{clock::Clock, DefaultDirectRateLimiter, Quota, RateLimiter};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use super::retry_after_seconds;
pub(super) use super::tiers::is_anonymous_public_route;

/// A process-local total budget shared by every anonymous public Trigger route.
pub(super) struct AnonymousPublicBudget {
    rate: DefaultDirectRateLimiter,
    inflight: Arc<Semaphore>,
}

impl AnonymousPublicBudget {
    pub(super) fn new(per_minute: NonZeroU32, concurrency: NonZeroU32) -> Self {
        Self {
            rate: RateLimiter::direct(Quota::per_minute(per_minute)),
            inflight: Arc::new(Semaphore::new(concurrency.get() as usize)),
        }
    }

    pub(super) fn try_admit(&self) -> Result<OwnedSemaphorePermit, u64> {
        let permit = self
            .inflight
            .clone()
            .try_acquire_owned()
            .map_err(|_| 1_u64)?;
        match self.rate.check() {
            Ok(()) => Ok(permit),
            Err(refusal) => Err(retry_after_seconds(
                refusal.wait_time_from(self.rate.clock().now()),
            )),
        }
    }
}
