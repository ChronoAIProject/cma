//! One gateway-wide limiter shared by `/console/login` and `/console/callback`.
//! Before sign-in a request has no identity to key on, so the limit is
//! global: anyone can delay console sign-in, but never ingress or tools, and
//! never push more than the configured token requests a minute to NyxID.
use std::num::NonZeroU32;
use tokio::sync::{Semaphore, SemaphorePermit};

use axum::{http::StatusCode, response::Response};
use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};

use super::{pages::signin, redirect::HOME};
use crate::telemetry::names;

pub(crate) const RATE_LIMITED: &str = "Too many sign-in attempts; try again in a minute.";

const ACTIVE_EXCHANGES: usize = 4;
const WAITING_EXCHANGES: usize = 96;

pub(crate) enum Step {
    Start,
    Callback,
}

pub(crate) struct LoginLimiter {
    exchanges: Semaphore,
    waiters: Semaphore,
    steps: DefaultDirectRateLimiter,
    starts: DefaultDirectRateLimiter,
}

impl LoginLimiter {
    pub(crate) fn new(per_minute: u32) -> Self {
        let rate = NonZeroU32::new(per_minute).unwrap_or(NonZeroU32::MIN);
        // An opening burst must leave room in the shared step budget for its
        // callbacks. The total allowance still applies to every request.
        let starts = NonZeroU32::new(rate.get().div_ceil(2)).unwrap();
        Self {
            exchanges: Semaphore::new(ACTIVE_EXCHANGES),
            waiters: Semaphore::new(WAITING_EXCHANGES),
            steps: RateLimiter::direct(Quota::per_minute(rate)),
            starts: RateLimiter::direct(Quota::per_minute(starts)),
        }
    }

    pub(crate) async fn exchange_permit(&self) -> Option<SemaphorePermit<'_>> {
        if let Ok(active) = self.exchanges.try_acquire() {
            return Some(active);
        }
        let _waiting = self.waiters.try_acquire().ok()?;
        self.exchanges.acquire().await.ok()
    }

    /// Admit one sign-in step (`None`), or answer the same-origin sign-in
    /// page with 429.
    pub(crate) fn refusal(&self, step: Step) -> Option<Response> {
        if (matches!(step, Step::Callback) || self.starts.check().is_ok())
            && self.steps.check().is_ok()
        {
            return None;
        }
        metrics::counter!(names::CONSOLE_LOGINS, names::OUTCOME => "rate_limited").increment(1);
        tracing::warn!(outcome = "rate_limited", "console login");
        Some(signin::sign_in(
            StatusCode::TOO_MANY_REQUESTS,
            HOME,
            Some(RATE_LIMITED),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn cancelling_a_queued_exchange_returns_its_place() {
        let limiter = LoginLimiter::new(200);
        let mut active = Vec::new();
        for _ in 0..ACTIVE_EXCHANGES {
            active.push(limiter.exchange_permit().await.unwrap());
        }
        let mut waiting = Vec::new();
        for _ in 0..WAITING_EXCHANGES {
            tokio::task::yield_now().await;
            let mut request = Box::pin(limiter.exchange_permit());
            assert!(futures_util::poll!(&mut request).is_pending());
            waiting.push(request);
        }
        assert!(limiter.exchange_permit().await.is_none());
        drop(waiting.pop());
        let mut next = Box::pin(limiter.exchange_permit());
        assert!(futures_util::poll!(&mut next).is_pending());
        drop(waiting);
        drop(active.pop());
        drop(next.await.expect("one freed exchange slot"));
        drop(active);
        assert_eq!(limiter.exchanges.available_permits(), ACTIVE_EXCHANGES);
        assert_eq!(limiter.waiters.available_permits(), WAITING_EXCHANGES);
    }

    #[tokio::test]
    async fn the_limit_answers_the_429_sign_in_page() {
        let limiter = LoginLimiter::new(2);
        assert!(limiter.refusal(Step::Start).is_none());
        assert!(limiter.refusal(Step::Callback).is_none());
        let refused = limiter.refusal(Step::Callback).unwrap();
        assert_eq!(refused.status(), StatusCode::TOO_MANY_REQUESTS);
        let body = axum::body::to_bytes(refused.into_body(), 1 << 20)
            .await
            .unwrap();
        let page = String::from_utf8(body.to_vec()).unwrap();
        assert!(page.contains(RATE_LIMITED));
        assert!(page.contains("href=\"/console/login?return_to=%2Fconsole\""));
    }
}
