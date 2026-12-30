//! Process-wide rate, in-flight and queue budgets.

use std::{future::Future, num::NonZeroU32, time::Duration};

use governor::{clock::Clock, DefaultDirectRateLimiter, Quota, RateLimiter};
use tokio::sync::{Semaphore, SemaphorePermit};
use tokio::time::{sleep_until, Instant};

use crate::outgoing::retry_after_seconds;

#[derive(Debug)]
pub enum Refusal {
    Limited(u64),
    Draining,
}

/// A process-local total budget shared by requests admitted to it.
pub struct AnonymousPublicBudget {
    rate: DefaultDirectRateLimiter,
    inflight: Semaphore,
    waiting: Semaphore,
    queue_wait: Duration,
}

impl AnonymousPublicBudget {
    // formal: core — Bound parking slots by the uncovered part of the short burst. | rules::pending_slots
    pub fn new(
        per_minute: NonZeroU32,
        concurrency: NonZeroU32,
        burst_limit: u32,
        queue_wait: Duration,
    ) -> Self {
        Self {
            rate: RateLimiter::direct(Quota::per_minute(per_minute)),
            inflight: Semaphore::new(concurrency.get() as usize),
            // Only park the part of a burst that cannot already run.
            waiting: Semaphore::new(crate::rules::pending_slots(
                per_minute.get(),
                concurrency.get(),
                burst_limit,
            ) as usize),
            queue_wait,
        }
    }

    // formal: blocked — Allocate or queue a permit and honor withdrawal before timeout before acquisition. The select and governor contracts remain open. | admission_waiters_and_stage_refusal_order
    pub async fn acquire(
        &self,
        withdrawn: impl Future<Output = ()>,
    ) -> Result<SemaphorePermit<'_>, Refusal> {
        let permit = match self.inflight.try_acquire() {
            Ok(permit) => permit,
            Err(_) => {
                let _waiting = self
                    .waiting
                    .try_acquire()
                    .map_err(|_| Refusal::Limited(1))?;
                let until = Instant::now() + self.queue_wait;
                tokio::select! {
                    biased;
                    _ = withdrawn => return Err(Refusal::Draining),
                    _ = sleep_until(until) => return Err(Refusal::Limited(1)),
                    permit = self.inflight.acquire() => permit.map_err(|_| Refusal::Limited(1))?,
                }
            }
        };
        self.rate.check().map_err(|refusal| {
            Refusal::Limited(retry_after_seconds(
                refusal.wait_time_from(self.rate.clock().now()),
            ))
        })?;
        Ok(permit)
    }
}
