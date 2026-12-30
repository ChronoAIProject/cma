//! Decisions shared by migration completion writes and uncertain-commit reads.

use super::{abort::UNSETTLED, Result};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("completion_rules_spec.rs");

/// Rule — An abort must settle the phase corresponding to its dispatch status.
#[cfg_attr(verus_keep_ghost, verus_spec(phase => ensures settlement_phase_rule(dispatched, phase)))]
pub fn settlement_phase(dispatched: bool) -> &'static str {
    if dispatched {
        "draining"
    } else {
        "pending"
    }
}

/// Rule — An ordinary completion requires no barrier or a settled barrier.
#[cfg_attr(verus_keep_ghost, verus_spec(expected => ensures
    completion_authority_rule(abort_phase, observed_barrier, expected)
))]
pub fn completion_authority(
    abort_phase: Option<&'static str>,
    observed_barrier: Option<Option<&str>>,
) -> Result<Option<&'static str>> {
    if abort_phase.is_some() {
        return Ok(abort_phase);
    }
    let allows_completion = match observed_barrier {
        None => true,
        Some(Some(state)) => state == "settled",
        Some(None) => false,
    };
    if allows_completion {
        Ok(None)
    } else {
        Err(UNSETTLED)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CompletionReceipt {
    pub status: &'static str,
    pub changed: Option<i64>,
    pub reason: Option<&'static str>,
}

/// Rule — A completed attempt records its exact count. A failed attempt records its exact reason.
#[cfg_attr(verus_keep_ghost, verus_spec(receipt => ensures completion_receipt_rule(outcome, receipt)))]
pub fn completion_receipt(outcome: Result<i64>) -> CompletionReceipt {
    match outcome {
        Ok(value) => CompletionReceipt {
            status: "completed",
            changed: Some(value),
            reason: None,
        },
        Err(reason) => CompletionReceipt {
            status: "failed",
            changed: None,
            reason: Some(reason),
        },
    }
}
