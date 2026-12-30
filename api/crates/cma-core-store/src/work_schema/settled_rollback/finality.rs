//! Custody and generation checks for a settled runtime rollback.

use cma_sandbox_domain::lease::{LeaseObservation, MajorOpKind};
use cma_sandbox_domain::status::SandboxStatus;
use cma_sandbox_domain::OpExecPhase;

use super::rules::ReceiptBounds;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("finality_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(eligible => ensures settled_rollback_sandbox_eligible(status, active_work, followup, eligible)))]
pub fn sandbox_eligible(status: SandboxStatus, active_work: bool, followup: bool) -> bool {
    matches!(status, SandboxStatus::Active | SandboxStatus::Paused) && !active_work && !followup
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RollbackFinality<'a> {
    pub operation: &'a str,
    pub committed_phase: &'a str,
    pub boot_id: Option<Option<&'a str>>,
    pub bounds: ReceiptBounds,
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures settled_rollback_lease_finality(lease, receipt, terminal_fence, runtime_boot, generation_high_water, matches)))]
pub fn lease_confirms_rollback(
    lease: &LeaseObservation<'_>,
    receipt: RollbackFinality<'_>,
    terminal_fence: Option<i64>,
    runtime_boot: Option<&str>,
    generation_high_water: u64,
) -> bool {
    if !matches!(terminal_fence, Some(fence) if fence >= 0 && fence as u64 == lease.fence) {
        return false;
    }
    let phase = match lease.phase {
        OpExecPhase::Executing => "executing",
        OpExecPhase::FencingRollback => "fencing_rollback",
    };
    if receipt.committed_phase != phase {
        return false;
    }
    let bounds = receipt.bounds;
    if matches!(lease.kind, MajorOpKind::UpdateSandboxImage) {
        let boot_matches = match (receipt.boot_id, runtime_boot) {
            (Some(None), None) => true,
            (Some(Some(stored)), Some(retained)) => stored == retained,
            _ => false,
        };
        matches!(lease.phase, OpExecPhase::FencingRollback)
            && receipt.operation == lease.id
            && bounds.write_fence == lease.fence
            && bounds.origin_fence == lease.origin
            && bounds.target_deadline_at_ms == lease.deadline_ms
            && boot_matches
            && bounds.generation == generation_high_water
    } else {
        lease.fence > bounds.write_fence && bounds.generation <= generation_high_water
    }
}
