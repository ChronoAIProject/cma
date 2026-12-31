//! Observe uninterrupted execution without counting time suspended in the executor.
use super::rules::{poll_step, replaces_longest, PollStep};
use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll},
    time::{Duration, Instant},
};

pub trait Clock: Send {
    fn now(&self) -> Instant;
}

#[derive(Clone, Copy, Default)]
pub struct MonotonicClock;
impl Clock for MonotonicClock {
    // formal: no decision — Read the monotonic clock.
    fn now(&self) -> Instant {
        Instant::now()
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct SectionStats {
    pub sections: u64,
    pub longest_section: Duration,
    pub longest_poll: Duration,
}

pub struct ExecutionSections<C> {
    clock: C,
    started: Option<Instant>,
    stats: SectionStats,
}

impl<C: Clock> ExecutionSections<C> {
    // formal: no decision — Start the first section at the current time.
    pub fn new(clock: C) -> Self {
        let started = Some(clock.now());
        Self {
            clock,
            started,
            stats: SectionStats::default(),
        }
    }

    // formal: no decision — Poll the caller's future in place.
    pub async fn observe<F: Future + Send>(&mut self, future: F, record_poll: bool) -> F::Output {
        tokio::pin!(future);
        Observed {
            sections: self,
            future: future.as_mut(),
            record_poll,
        }
        .await
    }

    // formal: core — End the running section and keep the longest one. | Rust clock | A suspended observer has no running section. | agent_log_storage::scan_telemetry::rules::replaces_longest
    pub fn suspend(&mut self, now: Instant) {
        if let Some(started) = self.started.take() {
            self.stats.sections = self.stats.sections.saturating_add(1);
            let section = now.saturating_duration_since(started);
            if replaces_longest(self.stats.longest_section.as_nanos(), section.as_nanos()) {
                self.stats.longest_section = section;
            }
        }
    }

    // formal: core — Keep the longest finished poll. | Rust clock | Compare whole nanoseconds. | agent_log_storage::scan_telemetry::rules::replaces_longest
    fn measure_poll(&mut self, poll: Duration) {
        if replaces_longest(self.stats.longest_poll.as_nanos(), poll.as_nanos()) {
            self.stats.longest_poll = poll;
        }
    }

    // formal: no decision — Read the caller's clock.
    pub fn now(&self) -> Instant {
        self.clock.now()
    }
    // formal: no decision — Return the start of the running section.
    pub fn started_at(&self) -> Option<Instant> {
        self.started
    }
    // formal: no decision — Start the next section.
    pub fn resume(&mut self, now: Instant) {
        self.started = Some(now);
    }
    // formal: core — End the last section and return the sums. | agent_log_storage::scan_telemetry::rules::replaces_longest
    pub fn finish(&mut self) -> SectionStats {
        self.suspend(self.clock.now());
        self.stats
    }
}

// A named future keeps the borrowed cursor's Send proof local without boxing
// each row or hiding its poll boundary behind another task.
struct Observed<'a, 'f, C, F> {
    sections: &'a mut ExecutionSections<C>,
    future: Pin<&'f mut F>,
    record_poll: bool,
}
impl<C: Clock, F: Future> Future for Observed<'_, '_, C, F> {
    type Output = F::Output;

    // formal: core — End the section when the executor waits, else measure the poll on request. | Rust future | Poll the inner future once between two clock reads. | agent_log_storage::scan_telemetry::rules::poll_step
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        let started = this.sections.clock.now();
        this.sections.started.get_or_insert(started);
        let result = this.future.as_mut().poll(cx);
        let finished = this.sections.clock.now();
        match poll_step(result.is_pending(), this.record_poll) {
            PollStep::Suspend => this.sections.suspend(finished),
            PollStep::Measure => {
                let poll = finished.saturating_duration_since(started);
                this.sections.measure_poll(poll);
            }
            PollStep::Keep => {}
        }
        result
    }
}

#[cfg(test)]
#[path = "execution_sections_tests.rs"]
mod tests;
