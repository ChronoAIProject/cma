//! Bounded process-local diagnostics for hot paths. Call sites supply fixed labels.
use std::{
    collections::BTreeSet,
    sync::Mutex,
    time::{Duration, Instant},
};

pub const PERIOD: Duration = Duration::from_secs(60);
pub const SLOW: Duration = Duration::from_millis(100);

#[derive(Clone, Copy)]
pub enum Outcome {
    Healthy,
    Slow,
    Failed,
    Timeout,
    Cancelled,
    Unknown,
    Recovered,
}

#[derive(Default)]
struct Counts {
    outcomes: [u64; 7],
    max_us: u64,
    suppressed: u64,
}

#[derive(Default)]
struct Budget {
    start: Option<Instant>,
    // Bound each outcome independently so slow traffic cannot hide failures.
    keys: [BTreeSet<[&'static str; 3]>; 7],
}

impl Budget {
    fn admit(&mut self, now: Instant, kind: Outcome, key: [&'static str; 3]) -> bool {
        if self
            .start
            .is_none_or(|start| now.duration_since(start) >= PERIOD)
        {
            *self = Self {
                start: Some(now),
                ..Self::default()
            };
        }
        let keys = &mut self.keys[kind as usize];
        keys.len() < 4 && keys.insert(key)
    }
}

/// Returns a level for an observation. Suppressed details still count in the summary.
pub struct Window(Mutex<Option<State>>);

#[derive(Default)]
struct State {
    start: Option<Instant>,
    counts: Counts,
    budget: Budget,
}

impl Window {
    pub const fn new() -> Self {
        Self(Mutex::new(None))
    }

    pub fn record(
        &self,
        key: [&'static str; 3],
        elapsed: Duration,
        outcome: Outcome,
    ) -> Option<tracing::Level> {
        if tracing::dispatcher::get_default(|dispatch| {
            dispatch.is::<tracing::subscriber::NoSubscriber>()
        }) {
            return None;
        }
        self.record_at(Instant::now(), key, elapsed, outcome)
    }

    fn record_at(
        &self,
        now: Instant,
        key: [&'static str; 3],
        elapsed: Duration,
        outcome: Outcome,
    ) -> Option<tracing::Level> {
        let mut state = self.0.lock().unwrap_or_else(|error| error.into_inner());
        let state = state.get_or_insert_with(State::default);
        state.start.get_or_insert(now);
        let counts = &mut state.counts;
        let count = &mut counts.outcomes[outcome as usize];
        *count = count.saturating_add(1);
        counts.max_us = counts
            .max_us
            .max(elapsed.as_micros().min(u128::from(u64::MAX)) as u64);
        match outcome {
            Outcome::Healthy => Some(tracing::Level::DEBUG),
            _ if !state.budget.admit(now, outcome, key) => {
                counts.suppressed = counts.suppressed.saturating_add(1);
                None
            }
            Outcome::Recovered => Some(tracing::Level::INFO),
            _ => Some(tracing::Level::WARN),
        }
    }

    fn drain(&self, now: Instant) -> Option<(Duration, Counts)> {
        let mut state = self.0.lock().unwrap_or_else(|error| error.into_inner());
        let state = state.as_mut()?;
        let elapsed = now.duration_since(state.start?);
        if elapsed < PERIOD {
            return None;
        }
        state.start = None;
        Some((elapsed, std::mem::take(&mut state.counts)))
    }

    pub fn emit(&self, component: &'static str) {
        if let Some((window, counts)) = self.drain(Instant::now()) {
            let [healthy, slow, failed, timeout, cancelled, unknown, recovered] = counts.outcomes;
            tracing::info!(parent: None, component, window_ms = window.as_millis() as u64,
                healthy, slow, failed, timeout, cancelled, unknown, recovered,
                max_us = counts.max_us, suppressed = counts.suppressed,
                "Diagnostic activity summary");
        }
    }
}

impl Default for Window {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tracing::Level;

    #[test]
    fn limits_repeated_details_and_preserves_another_outcome_and_summary_counts() {
        let window = Window::new();
        let now = Instant::now();
        let key = ["pool", "phase", "operation"];
        assert_eq!(
            window.record_at(now, key, Duration::ZERO, Outcome::Healthy),
            Some(Level::DEBUG)
        );
        for label in ["phase", "next", "third", "fourth"] {
            assert_eq!(
                window.record_at(now, ["pool", label, "operation"], SLOW, Outcome::Slow),
                Some(Level::WARN)
            );
        }
        assert_eq!(window.record_at(now, key, SLOW, Outcome::Slow), None);
        assert_eq!(
            window.record_at(now, ["pool", "overflow", "operation"], SLOW, Outcome::Slow),
            None
        );
        assert_eq!(
            window.record_at(now, key, Duration::ZERO, Outcome::Failed),
            Some(Level::WARN)
        );
        assert!(window
            .drain(now + PERIOD - Duration::from_nanos(1))
            .is_none());
        let (_, counts) = window.drain(now + PERIOD).unwrap();
        assert_eq!(counts.outcomes, [1, 6, 1, 0, 0, 0, 0]);
        assert_eq!(counts.suppressed, 2);
        assert!(window.drain(now + PERIOD).is_none());
        assert_eq!(
            window.record_at(now + PERIOD, key, SLOW, Outcome::Slow),
            Some(Level::WARN)
        );
    }
}
