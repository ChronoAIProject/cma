//! Decide whether a member may end a lease, and when the ended lease ends.

use cma_sandbox_domain::{
    lease::{LeaseObservation, MajorOpKind},
    OpExecPhase,
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("displaced_lease_rules_spec.rs");

/// What a release asks of the stored Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeaseRelease {
    /// The lease names no owner. Nothing is written.
    Unowned,
    /// The store cannot hold this fence.
    Unreadable,
    Held {
        fence: i64,
    },
}

/// The end of a released lease: this long before the time of the server, but not before `first_ms`.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EndedLease {
    pub first_ms: i64,
    pub before_now_ms: i64,
}

// Rule — Only a lease with a named owner is released, and only under its exact fence.
#[cfg_attr(verus_keep_ghost, verus_spec(release => ensures agent_lease_release_rule(owner, fence, release)))]
pub fn lease_release(owner: &str, fence: u64) -> LeaseRelease {
    if owner.is_empty() {
        LeaseRelease::Unowned
    } else if fence > i64::MAX as u64 {
        LeaseRelease::Unreadable
    } else {
        LeaseRelease::Held {
            fence: fence as i64,
        }
    }
}

// Rule — A released lease has ended for every time of the server, and its end is never zero.
#[cfg_attr(verus_keep_ghost, verus_spec(ended => ensures agent_lease_end_rule(ended)))]
pub fn ended_lease() -> EndedLease {
    EndedLease {
        first_ms: 1,
        before_now_ms: 1_000,
    }
}

// Rule — An executing attempt also releases a rollback that began meanwhile. A rollback releases only itself.
#[cfg_attr(verus_keep_ghost, verus_spec(phases => ensures released_phases_rule(phase, phases@)))]
pub fn released_phases(phase: OpExecPhase) -> Vec<OpExecPhase> {
    let mut phases = Vec::new();
    if matches!(phase, OpExecPhase::Executing) {
        phases.push(OpExecPhase::Executing);
    }
    phases.push(OpExecPhase::FencingRollback);
    phases
}

/// The stored lease that a release ends. Its end must be a whole number later than the server clock.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct HeldLease<'a> {
    /// The ID of the row that holds the lease.
    pub row: &'a str,
    pub operation: &'a str,
    pub kind: MajorOpKind,
    pub fence: i64,
    pub owner: &'a str,
    pub deadline_ms: i64,
    pub phases: Vec<OpExecPhase>,
    /// The stored types of a whole number.
    pub end_types: (&'static str, &'static str),
}

// Rule — A release ends only the live lease of exactly this operation, kind, fence, owner and deadline on this row. A running operation may have begun its rollback since. A rollback never runs again.
#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures displaced_lease_rule(row, lease, fence, held)))]
pub fn held_lease<'a>(row: &'a str, lease: &LeaseObservation<'a>, fence: i64) -> HeldLease<'a> {
    let phases = released_phases(lease.phase);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        let last = phases@.len() - 1;
        assert(phases@[last] is FencingRollback && (lease.phase is Executing ==> phases@[0] is Executing));
    }
    HeldLease {
        row,
        operation: lease.id,
        kind: lease.kind,
        fence,
        owner: lease.owner,
        deadline_ms: lease.deadline_ms,
        phases,
        end_types: ("int", "long"),
    }
}
