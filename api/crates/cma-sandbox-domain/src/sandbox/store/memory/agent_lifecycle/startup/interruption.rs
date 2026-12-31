//! Retained startup interruption and the exact Agent readback comparison.

use crate::agent::Agent;
use crate::lease::{LeaseObservation, MajorOpKind};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("interruption_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemoryStartupInterruption {
    pub operation_id: String,
    pub kind: MajorOpKind,
    pub fence: u64,
    pub cutoff_seq: u64,
}

impl MemoryStartupInterruption {
    // formal: core — Borrow the actual Agent fence, sequence and current lease. | sandbox::store::memory::agent_lifecycle::startup::interruption::startup_interruption_matches
    pub fn matches(&self, agent: &Agent) -> bool {
        startup_interruption_matches(
            self,
            agent.operation_fence(),
            agent.conversation.last_seq,
            agent.operation_lease().map(|lease| lease.observe()),
        )
    }
}

/// Readback must have crossed the original fence and event cutoff.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_interruption_rule(interruption, observed_fence, last_seq, lease, result)))]
pub fn startup_interruption_matches(
    interruption: &MemoryStartupInterruption,
    observed_fence: u64,
    last_seq: u64,
    lease: Option<LeaseObservation<'_>>,
) -> bool {
    if observed_fence < interruption.fence || last_seq < interruption.cutoff_seq {
        return false;
    }
    match lease {
        None => true,
        Some(lease) => lease.fence != interruption.fence
            || (lease.id == interruption.operation_id.as_str() && lease.kind == interruption.kind),
    }
}
