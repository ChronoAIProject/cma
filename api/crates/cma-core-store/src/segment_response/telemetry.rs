//! Fixed-cardinality outcomes; never retain an Agent, command or output value.
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

pub(super) use super::rules::ReadOutcome as Outcome;
use super::rules::{read_count_next, read_counter};

static COUNTS: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];
static CHANGED: AtomicBool = AtomicBool::new(false);

/// Errors, timeouts and cancellation retain their first failed observation.
pub(super) struct Attempt(Outcome);

impl Attempt {
    // formal: no decision — Start every attempt as failed until a reader finishes it.
    pub(super) fn new() -> Self {
        Self(Outcome::Failed)
    }

    // formal: no decision — Retain the reader's reported outcome.
    pub(super) fn finish(&mut self, outcome: Outcome) {
        self.0 = outcome;
    }
}

impl Drop for Attempt {
    // formal: core — Advance the counter of the retained outcome once and record the change. | segment_response::rules::read_counter
    fn drop(&mut self) {
        let _ = COUNTS[read_counter(self.0).slot].fetch_update(
            Ordering::Relaxed,
            Ordering::Relaxed,
            |count| Some(read_count_next(count)),
        );
        CHANGED.store(true, Ordering::Release);
    }
}

// formal: core — After a recorded change, report every outcome's counter under its own label in the existing order. | segment_response::rules::read_counter
pub fn emit() {
    if !CHANGED.swap(false, Ordering::Acquire) {
        return;
    }
    for outcome in [
        Outcome::Bounded,
        Outcome::Untrusted,
        Outcome::Budget,
        Outcome::Model,
        Outcome::Failed,
    ] {
        let counter = read_counter(outcome);
        tracing::info!(target: "cma::store::segment_response::telemetry", parent: None,
            metric = "cma_response_source_reads_total",
            outcome = counter.outcome, value = COUNTS[counter.slot].load(Ordering::Relaxed),
            "Response source read counter");
    }
}
