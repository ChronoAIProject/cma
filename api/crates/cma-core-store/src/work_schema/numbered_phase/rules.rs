//! Decisions shared by the numbered Sandbox phase filter's BSON fields and guards.

use cma_kit_mongo::integer::signed_value;
use cma_sandbox_domain::lease::MajorOpKind;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PhaseFilterFacts {
    pub is_sandbox: bool,
    pub kind: MajorOpKind,
    pub fence: u64,
    pub owner_epoch: u64,
    pub runtime_generation: u64,
    pub attempt: u32,
    pub require_lease: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PhaseFilterRefusal {
    Resource,
    Fence,
    OwnerEpoch,
    RuntimeGeneration,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PhaseOwnerEpoch {
    Pending,
    Exact(i64),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PhaseAttempt {
    LegacyZero,
    Exact(i64),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PhaseFilterPlan {
    pub fence: i64,
    pub owner_epoch: PhaseOwnerEpoch,
    pub runtime_generation: i64,
    pub attempt: PhaseAttempt,
    pub require_lease: bool,
}

// Rule — Reject a foreign resource, then out-of-range fence, epoch, and generation; bind the original attempt and lease mode.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures numbered_phase_filter_plan(facts, result)))]
pub fn plan(facts: PhaseFilterFacts) -> Result<PhaseFilterPlan, PhaseFilterRefusal> {
    if !facts.is_sandbox {
        return Err(PhaseFilterRefusal::Resource);
    }
    let Some(fence) = signed_value(facts.fence) else {
        return Err(PhaseFilterRefusal::Fence);
    };
    let Some(epoch) = signed_value(facts.owner_epoch) else {
        return Err(PhaseFilterRefusal::OwnerEpoch);
    };
    let Some(runtime_generation) = signed_value(facts.runtime_generation) else {
        return Err(PhaseFilterRefusal::RuntimeGeneration);
    };
    let owner_epoch = if epoch == 0
        && matches!(
            facts.kind,
            MajorOpKind::ReviveSandbox | MajorOpKind::UpdateSandboxImage
        ) {
        PhaseOwnerEpoch::Pending
    } else {
        PhaseOwnerEpoch::Exact(epoch)
    };
    let attempt = if facts.attempt == 0 {
        PhaseAttempt::LegacyZero
    } else {
        PhaseAttempt::Exact(facts.attempt as i64)
    };
    Ok(PhaseFilterPlan {
        fence,
        owner_epoch,
        runtime_generation,
        attempt,
        require_lease: facts.require_lease,
    })
}
