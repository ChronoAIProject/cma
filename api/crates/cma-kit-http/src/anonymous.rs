//! Process-wide rate, in-flight and queue budgets.

use std::{
    future::{poll_fn, Future},
    num::NonZeroU32,
    pin::pin,
    task::Poll,
    time::Duration,
};

use governor::{clock::Clock, DefaultDirectRateLimiter, Quota, RateLimiter};
use tokio::sync::{Semaphore, SemaphorePermit};
use tokio::time::{sleep_until, Instant};

use crate::outgoing::retry_after_seconds;
use crate::rules::{anonymous_charge, queue_poll_order, queue_result, QueuePoll, QueueRefusal};

pub use crate::rules::Refusal;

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

    // formal: blocked — Tokio Semaphore and Future::poll provide readiness. queue_poll_order sets priority, queue_result maps the selected event, and anonymous_charge returns the permit or the governor's rounded wait. | caller_sets_queue_capacity_and_wait
    pub async fn acquire(
        &self,
        withdrawn: impl Future<Output = ()>,
    ) -> Result<SemaphorePermit<'_>, Refusal> {
        let permit = match self.inflight.try_acquire() {
            Ok(permit) => permit,
            Err(_) => {
                let _waiting = queue_result(
                    self.waiting
                        .try_acquire()
                        .map_err(|_| QueueRefusal::Capacity),
                )?;
                let mut withdrawn = pin!(withdrawn);
                let mut deadline = pin!(sleep_until(Instant::now() + self.queue_wait));
                let mut inflight = pin!(self.inflight.acquire());
                let wait = poll_fn(|cx| {
                    for stage in queue_poll_order() {
                        match stage {
                            QueuePoll::Withdrawal => {
                                if withdrawn.as_mut().poll(cx).is_ready() {
                                    return Poll::Ready(Err(QueueRefusal::Withdrawn));
                                }
                            }
                            QueuePoll::Deadline => {
                                if deadline.as_mut().poll(cx).is_ready() {
                                    return Poll::Ready(Err(QueueRefusal::TimedOut));
                                }
                            }
                            QueuePoll::Permit => {
                                if let Poll::Ready(permit) = inflight.as_mut().poll(cx) {
                                    return Poll::Ready(permit.map_err(|_| QueueRefusal::Capacity));
                                }
                            }
                        }
                    }
                    Poll::Pending
                });
                // Keep Tokio's cooperative-budget check around each poll.
                let result = tokio::select! { biased; result = wait => result };
                queue_result(result)?
            }
        };
        let wait =
            self.rate.check().err().map(|refusal| {
                retry_after_seconds(refusal.wait_time_from(self.rate.clock().now()))
            });
        anonymous_charge(permit, wait)
    }
}
