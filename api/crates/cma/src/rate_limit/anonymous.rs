//! Process-wide protection for anonymous public Trigger reads.

use std::{num::NonZeroU32, time::Duration};

use governor::{clock::Clock, DefaultDirectRateLimiter, Quota, RateLimiter};
use tokio::sync::{Semaphore, SemaphorePermit};
use tokio::time::{sleep_until, Instant};

use super::{
    retry_after_seconds,
    tiers::{exact_path_segments, is_public_trigger_preview},
};

const MAX_PENDING_VISITS: u32 = 100;
const MAX_QUEUE_WAIT: Duration = Duration::from_secs(8);

#[derive(Debug)]
pub(super) enum Refusal {
    Limited(u64),
    Draining,
}

/// A process-local total budget shared by every anonymous public Trigger route.
pub(super) struct AnonymousPublicBudget {
    rate: DefaultDirectRateLimiter,
    inflight: Semaphore,
    waiting: Semaphore,
}

impl AnonymousPublicBudget {
    pub(super) fn new(per_minute: NonZeroU32, concurrency: NonZeroU32) -> Self {
        Self {
            rate: RateLimiter::direct(Quota::per_minute(per_minute)),
            inflight: Semaphore::new(concurrency.get() as usize),
            // Only park the part of a burst that cannot already run.
            waiting: Semaphore::new(
                per_minute
                    .get()
                    .min(MAX_PENDING_VISITS)
                    .saturating_sub(concurrency.get()) as usize,
            ),
        }
    }

    pub(super) async fn admit(&self) -> Result<SemaphorePermit<'_>, Refusal> {
        let permit = match self.inflight.try_acquire() {
            Ok(permit) => permit,
            Err(_) => {
                let _waiting = self
                    .waiting
                    .try_acquire()
                    .map_err(|_| Refusal::Limited(1))?;
                let until = Instant::now() + MAX_QUEUE_WAIT;
                let withdrawn = async {
                    let Some(mut drain) = layer1_public::request_custody::drain() else {
                        return std::future::pending().await;
                    };
                    let _ = drain.wait_for(|draining| *draining).await;
                };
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

pub(super) fn is_anonymous_public_route(path: &str) -> bool {
    if path.ends_with('/') || path.contains("//") {
        return false;
    }
    is_public_trigger_preview(path)
        || exact_path_segments(path, &["api", "v1", "triggers", "public", "*", "open", "*"])
        || exact_path_segments(
            path,
            &["api", "v1", "triggers", "public", "*", "entry-intent"],
        )
}
