//! One drain deadline, one active driver and one retained outcome.

use crate::ownership::lease_span_is_live;
use crate::receiver::{drain_outcome_to_publish, DrainCause};
use std::{future::Future, sync::Mutex, time::Duration};
use tokio::time::Instant;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("drain_episode_spec.rs");

/// Maximum time reserved for a drain episode.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const DRAIN_EPISODE_CAP_NS: u64 = 23_000_000_000;

/// The original deadline that bounds all callers of one drain episode.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DrainDeadline {
    Process,
    EpisodeCap,
}

/// Rule — Use the process deadline at or before the 23-second cap. A later limit uses the episode cap.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures drain_deadline_result(process_span_ns, result)))]
pub fn drain_deadline(process_span_ns: i128) -> DrainDeadline {
    if process_span_ns <= DRAIN_EPISODE_CAP_NS as i128 {
        DrainDeadline::Process
    } else {
        DrainDeadline::EpisodeCap
    }
}

/// Rule — A successful drain logs completion. A failed drain logs incompletion.
#[cfg_attr(verus_keep_ghost, verus_spec(label => ensures drain_completion_label_result(result, label)))]
pub fn drain_completion_label<T, E>(result: &Result<T, E>) -> &'static str {
    match result {
        Ok(_) => "complete",
        Err(_) => "incomplete",
    }
}

pub struct DrainEpisode {
    pub until: Instant,
    pub membership_withdrawn: tokio::sync::OnceCell<()>,
    started: Instant,
    cause: DrainCause,
    driver: tokio::sync::Mutex<()>,
    outcome: Mutex<Option<Result<(), String>>>,
}

impl DrainEpisode {
    // formal: blocked — Sample the Tokio clock and choose the original process deadline or its cap through drain_deadline. | drain_episode::uses_the_exact_earlier_drain_deadline
    pub fn new(cause: DrainCause, limit: Instant) -> Self {
        let started = Instant::now();
        let capped = started + Duration::from_nanos(DRAIN_EPISODE_CAP_NS);
        let process_span = limit.saturating_duration_since(started).as_nanos() as i128;
        let until = match drain_deadline(process_span) {
            DrainDeadline::Process => limit,
            DrainDeadline::EpisodeCap => capped,
        };
        Self {
            until,
            membership_withdrawn: tokio::sync::OnceCell::new(),
            started,
            cause,
            driver: tokio::sync::Mutex::new(()),
            outcome: Mutex::new(None),
        }
    }

    // formal: blocked — Read the retained outcome around the driver lock, then run the timeout only under lease_span_is_live and retain the first result. | concurrent_and_repeated_callers_keep_one_original_deadline_and_first_outcome
    pub async fn run(&self, work: impl Future<Output = Result<(), String>>) -> Result<(), String> {
        if let Some(outcome) = self.outcome.lock().unwrap().clone() {
            return outcome;
        }
        let run = async {
            let _driver = self.driver.lock().await;
            if let Some(outcome) = self.outcome.lock().unwrap().clone() {
                return outcome;
            }
            self.retain(work.await)
        };
        let remaining = self.until.saturating_duration_since(Instant::now());
        let result = if lease_span_is_live(remaining.as_nanos() as i128) {
            tokio::time::timeout_at(self.until, run)
                .await
                .unwrap_or_else(|_| Err(timeout()))
        } else {
            Err(timeout())
        };
        self.retain(result)
    }

    // formal: blocked — Hold the mutex across drain_outcome_to_publish, its proved label and the first write. | concurrent_and_repeated_callers_keep_one_original_deadline_and_first_outcome
    fn retain(&self, result: Result<(), String>) -> Result<(), String> {
        let mut outcome = self.outcome.lock().unwrap();
        if let Some(result) = drain_outcome_to_publish(&outcome, result) {
            tracing::info!(parent: None,
                stage = "shutdown",
                cause = self.cause.label(),
                outcome = drain_completion_label(&result),
                elapsed_ms = self.started.elapsed().as_millis(),
                remaining_ms = self
                    .until
                    .saturating_duration_since(Instant::now())
                    .as_millis(),
                "Agent Manager drain finished"
            );
            *outcome = Some(result);
        }
        outcome.as_ref().unwrap().clone()
    }
}

// formal: no decision — Construct the existing drain deadline error text.
fn timeout() -> String {
    "Agent Manager drain exceeded its original deadline".into()
}

#[cfg(test)]
#[path = "drain_episode_tests.rs"]
mod tests;
