//! Process-local failure observations on the API's structured metrics log path.
use std::sync::atomic::{AtomicU64, Ordering};

use super::support::WorkerFailure;
use crate::operation_rules::{ledger_hold_total, runtime_hold, RuntimeHold};

static HOLDS: AtomicU64 = AtomicU64::new(0);

// formal: core — Forward the observed failure to the telemetry classifier | operation_rules::runtime_hold
pub fn observe(failure: &WorkerFailure) {
    record(&HOLDS, failure);
}

// formal: core — Send the classified failure to its metric and apply ledger_hold_total to the atomic count and root warning | operation_rules::runtime_hold
fn record(counter: &AtomicU64, failure: &WorkerFailure) {
    match runtime_hold(failure.class()) {
        RuntimeHold::Startup => {
            metrics::counter!("cma_runtime_startup_holds_total").increment(1);
            return;
        }
        RuntimeHold::Other => return,
        RuntimeHold::Ledger => {}
    }
    metrics::counter!("cma_runtime_ledger_holds_total").increment(1);
    let previous = counter
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |count| {
            Some(ledger_hold_total(count))
        })
        .unwrap_or_else(|count| count);
    // No runtime observation endpoint is called. In particular, an old runtime
    // reports neither occupancy nor a safe free-slot estimate. Never log detail
    // or inherit caller spans containing Agent/Sandbox identifiers or content.
    tracing::warn!(target: "cma::sandbox::agent_worker::ledger_telemetry", parent: None,
        reason = "runtime_ledger_capacity",
        failures_total = ledger_hold_total(previous),
        occupancy = "unknown", occupancy_support = "unknown",
        "agent runtime ledger hold observed"
    );
}

#[cfg(test)]
mod tests;
