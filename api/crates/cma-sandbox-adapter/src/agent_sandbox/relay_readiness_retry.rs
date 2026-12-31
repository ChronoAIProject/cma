//! Bounded recovery of the first native RuntimeStatus connection.

use std::{
    cell::Cell,
    future::Future,
    time::{Duration, SystemTime},
};
use tokio::time::Instant;

use super::relay_readiness_retry_policy::{
    relay_retry_before_deadline, relay_retry_outcome, relay_trace_outcome, RelayErrorKind,
    RelayMarkerKind, RelayTraceOutcome,
};

const RETRY_BUDGET: Duration = Duration::from_secs(3);
const RETRY_DELAYS: [Duration; 2] = [Duration::from_millis(250), Duration::from_secs(1)];

#[derive(Clone, Copy)]
enum Marker {
    Ready {
        at: Instant,
        observed_at: SystemTime,
    },
    Unreadable {
        at: Instant,
        deadline: Instant,
    },
    Invalid,
}

tokio::task_local! {
    static MARKER: Cell<Option<Marker>>;
}

pub struct RelayTraceIdentity<'a> {
    pub sandbox_id: &'a str,
    pub claim_uid: Option<&'a str>,
    pub pod_uid: &'a str,
    pub generation: u64,
}

// formal: no decision — Record the successful marker with its monotonic and wall-clock timestamps.
pub fn marker_ready() {
    let _ = MARKER.try_with(|marker| {
        marker.set(Some(Marker::Ready {
            at: Instant::now(),
            observed_at: SystemTime::now(),
        }));
    });
}

// formal: no decision — Record the unreadable marker with its supplied deadline and current monotonic time.
pub fn marker_failed(deadline: Instant) {
    let _ = MARKER.try_with(|marker| {
        marker.set(Some(Marker::Unreadable {
            at: Instant::now(),
            deadline,
        }))
    });
}

// formal: no decision — Record the caller's invalid marker in the current attempt.
pub fn marker_invalid() {
    let _ = MARKER.try_with(|marker| marker.set(Some(Marker::Invalid)));
}

// formal: no decision — Clear the current marker before the original request send boundary.
pub fn clear_marker() {
    let _ = MARKER.try_with(|marker| marker.set(None));
}

// formal: blocked — Run the initial and at most two original delayed opens. | Tokio time and original provider and deadline callbacks | Retain the first unreadable Unavailable result and the exact minimum deadline; Recheck work and actual time immediately before opening, and work again before returning a retry result. | relay_readiness_retry::relay_retry_preserves_original_error_and_deadlines
pub async fn retry_status<T, E, F>(
    trace: RelayTraceIdentity<'_>,
    work_deadline: impl Fn() -> Result<Option<Instant>, E>,
    classify: impl Fn(&E) -> RelayErrorKind,
    mut open: impl FnMut(bool) -> F,
) -> Result<T, E>
where
    F: Future<Output = Result<T, E>>,
{
    work_deadline()?;
    let started = Instant::now();
    let (initial, marker) = attempt(open(false)).await;
    let (first, (at, deadline)) =
        match observed_attempt(&trace, 0, started, initial, marker, &classify) {
            Ok(retry) => retry,
            Err(result) => return result,
        };
    let mut deadline = deadline.min(at + RETRY_BUDGET);
    for (retry, delay) in RETRY_DELAYS.into_iter().enumerate() {
        deadline = work_deadline()?.map_or(deadline, |work| deadline.min(work));
        let now = Instant::now();
        let next_open = now + delay;
        if !relay_retry_before_deadline(
            delay.as_nanos(),
            deadline
                .checked_duration_since(now)
                .map(|remaining| remaining.as_nanos()),
        ) {
            trace.record(retry + 1, started.elapsed(), "open", "deadline", None);
            return Err(first);
        }
        tokio::time::sleep_until(next_open).await;
        deadline = work_deadline()?.map_or(deadline, |work| deadline.min(work));
        if !relay_retry_before_deadline(
            0,
            deadline
                .checked_duration_since(Instant::now())
                .map(|remaining| remaining.as_nanos()),
        ) {
            trace.record(retry + 1, started.elapsed(), "open", "deadline", None);
            return Err(first);
        }
        let result = tokio::time::timeout_at(deadline, attempt(open(true))).await;
        match result {
            Ok((result, marker)) => {
                if let Err(result) =
                    observed_attempt(&trace, retry + 1, started, result, marker, &classify)
                {
                    work_deadline()?;
                    return result;
                }
            }
            Err(_) => {
                trace.record(retry + 1, started.elapsed(), "open", "deadline", None);
                return Err(first);
            }
        }
    }
    trace.record(
        RETRY_DELAYS.len(),
        started.elapsed(),
        "open",
        "exhausted",
        None,
    );
    Err(first)
}

// formal: blocked — Capture the original attempt and the marker observed in its own task-local scope. | Tokio task-local and original open future | Start with an empty marker and return it with the original result. | relay_readiness_retry::relay_retry_preserves_original_error_and_deadlines
async fn attempt<T, E>(open: impl Future<Output = Result<T, E>>) -> (Result<T, E>, Option<Marker>) {
    MARKER
        .scope(Cell::new(None), async {
            let result = open.await;
            (result, MARKER.with(Cell::get))
        })
        .await
}

// formal: blocked — Feed the original result and marker to both checked decisions. | Tokio and SystemTime timestamps and original error classifier | Record the exact attempt before applying the returned retry or terminal result. | relay_readiness_retry::relay_retry_preserves_original_error_and_deadlines
fn observed_attempt<T, E>(
    trace: &RelayTraceIdentity<'_>,
    index: usize,
    started: Instant,
    result: Result<T, E>,
    marker: Option<Marker>,
    classify: &impl Fn(&E) -> RelayErrorKind,
) -> Result<(E, (Instant, Instant)), Result<T, E>> {
    let result = result.map_err(|error| {
        let kind = classify(&error);
        (error, kind)
    });
    let (marker_kind, unreadable) = match marker {
        Some(Marker::Ready { .. }) => (Some(RelayMarkerKind::Ready), None),
        Some(Marker::Unreadable { at, deadline }) => {
            (Some(RelayMarkerKind::Unreadable), Some((at, deadline)))
        }
        Some(Marker::Invalid) => (Some(RelayMarkerKind::Invalid), None),
        None => (None, None),
    };
    let error = result.as_ref().err().map(|(_, kind)| *kind);
    match relay_trace_outcome(marker_kind, error) {
        RelayTraceOutcome::MarkerReady => {
            if let Some(Marker::Ready { at, observed_at }) = marker {
                trace.record(
                    index,
                    at.duration_since(started),
                    "marker",
                    "valid",
                    Some(observed_at),
                );
            }
        }
        RelayTraceOutcome::Open(reason) => {
            trace.record(index, started.elapsed(), "open", reason, None)
        }
        RelayTraceOutcome::Silent => {}
    }
    relay_retry_outcome(result, unreadable)
}

impl RelayTraceIdentity<'_> {
    // formal: no decision — Emit the original readiness event with its scoped identifiers and timestamps.
    fn record(
        &self,
        attempt: usize,
        elapsed: Duration,
        phase: &'static str,
        reason: &'static str,
        marker_at: Option<SystemTime>,
    ) {
        let marker_at_unix_ms = marker_at.and_then(|at| {
            at.duration_since(SystemTime::UNIX_EPOCH)
                .ok()
                .map(|elapsed| elapsed.as_millis() as u64)
        });
        tracing::info!(
            target: "layer3_adapter::agent_sandbox::relay_readiness_retry",
            sandbox_id = %self.sandbox_id,
            claim_uid = self.claim_uid,
            pod_uid = %self.pod_uid,
            runtime_generation = self.generation,
            attempt, phase, reason,
            elapsed_ms = elapsed.as_millis() as u64,
            marker_at_unix_ms,
            "Initial runtime relay readiness"
        );
    }
}
