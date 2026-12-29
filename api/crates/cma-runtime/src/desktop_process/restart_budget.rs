use std::collections::VecDeque;
use std::time::Duration;

use cma_runtime::decisions::{
    restart_delay, restart_failure_expired, restart_healthy, FAILURE_LIMIT, FIRST_DELAY_SECONDS,
};
use tokio::time::Instant;

#[cfg(test)]
const FAILURE_WINDOW: Duration = Duration::from_secs(600);
#[cfg(test)]
const FIRST_DELAY: Duration = Duration::from_secs(FIRST_DELAY_SECONDS);
#[cfg(test)]
const MAX_DELAY: Duration = Duration::from_secs(16);

pub(super) struct RestartBudget {
    recent: VecDeque<Instant>,
    next_delay_seconds: u64,
}

impl RestartBudget {
    // formal: no decision — Initialize empty failure history and the first retry delay.
    pub(super) fn new() -> Self {
        Self {
            recent: VecDeque::new(),
            next_delay_seconds: FIRST_DELAY_SECONDS,
        }
    }

    /// A healthy period restores a fast retry while the failure window retains
    /// its history. Once exhausted, this desktop generation sequence ends.
    // formal: blocked — Expire failures using Tokio time and keep an exhausted generation terminal. | restart_delay_contract
    pub(super) fn failure(
        &mut self,
        now: Instant,
        ready_since: Option<Instant>,
    ) -> Option<Duration> {
        if self.recent.len() == FAILURE_LIMIT {
            return None;
        }
        while self
            .recent
            .front()
            .is_some_and(|failure| restart_failure_expired(now.duration_since(*failure).as_secs()))
        {
            self.recent.pop_front();
        }
        self.recent.push_back(now);
        let healthy =
            ready_since.is_some_and(|since| restart_healthy(now.duration_since(since).as_secs()));
        let delay = restart_delay(self.recent.len(), self.next_delay_seconds, healthy)?;
        self.next_delay_seconds = delay.next_seconds;
        Some(Duration::from_secs(delay.wait_seconds))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn five_failures_exhaust_the_window_despite_a_healthy_minute_each_time() {
        let mut budget = RestartBudget::new();
        for attempt in 0..5 {
            let ready = Instant::now();
            tokio::time::advance(Duration::from_secs(61)).await;
            let result = budget.failure(Instant::now(), Some(ready));
            assert_eq!(result, if attempt < 4 { Some(FIRST_DELAY) } else { None });
            tokio::time::advance(FIRST_DELAY).await;
        }
        tokio::time::advance(FAILURE_WINDOW).await;
        assert_eq!(budget.failure(Instant::now(), None), None);
    }

    #[tokio::test(start_paused = true)]
    async fn old_failures_expire_at_the_window_boundary() {
        let mut budget = RestartBudget::new();
        for expected in [1, 2, 4, 8] {
            assert_eq!(
                budget.failure(Instant::now(), None),
                Some(Duration::from_secs(expected))
            );
            tokio::time::advance(FIRST_DELAY).await;
        }
        tokio::time::advance(FAILURE_WINDOW - 4 * FIRST_DELAY).await;
        assert_eq!(budget.failure(Instant::now(), None), Some(MAX_DELAY));
        assert_eq!(budget.failure(Instant::now(), None), None);
    }
}
