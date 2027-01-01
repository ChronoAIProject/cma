//! Aggregate observations only: no Agent, owner, content or error identifiers.
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

#[derive(Clone, Copy)]
pub enum Event {
    Prepared,
    Reused,
    Failed,
    Busy,
    Fallback,
    Quarantined,
    QuarantineWritten,
    WriteScanAvoided,
    WindowScanAvoided,
}
const NAMES: [&str; 9] = [
    "prepared",
    "reused",
    "preparation_failed",
    "preparation_busy",
    "fallback",
    "quarantined",
    "quarantine_written",
    "write_scan_avoided",
    "window_scan_avoided",
];
static VALUES: [AtomicU64; 9] = [const { AtomicU64::new(0) }; 9];
static CHANGED: AtomicBool = AtomicBool::new(false);

// formal: no decision — Count one observation and mark the counters as changed.
pub fn record(event: Event) {
    let _ = VALUES[event as usize].fetch_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
        Some(value.saturating_add(1))
    });
    CHANGED.store(true, Ordering::Release);
}

// formal: blocked — Clear the changed flag and report each counter once when it was set. | std atomics and tracing subscriber | The atomic observations and the emitted events belong to their libraries. | agent_log_storage::activation_telemetry::tests::an_activation_snapshot_is_emitted_only_after_a_change
pub fn emit() {
    if CHANGED.swap(false, Ordering::Acquire) {
        for (counter, outcome) in VALUES.iter().zip(NAMES) {
            tracing::info!(target: "cma::store::agent_log_integrity::fleet::telemetry", parent: None,
                metric = "cma_agent_log_activation_total", outcome,
                value = counter.load(Ordering::Relaxed), "Agent log activation counter");
        }
    }
}

#[cfg(test)]
#[path = "activation_telemetry_tests.rs"]
mod tests;
