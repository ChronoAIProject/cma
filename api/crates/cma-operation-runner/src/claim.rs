//! Workspace custody selection for the in-memory and staged database writers.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("claim_spec.rs");

use cma_operation::claim::{self, Incumbent, LivePolicy, Presence};
pub use cma_operation::claim::{Action, Probe};

/// Workspace facts available before the operation is decoded.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkspaceProbe {
    /// Whether the operation field or typed effect exists. A stored null exists.
    pub operation_present: bool,
    pub preparing: bool,
    pub resolved_commit_present: bool,
    pub prepare_recovery_present: bool,
    pub attempts: u32,
    pub custody: ProbeCustody,
}

/// Ordinary custody at the point where the writer probes for the operation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeCustody {
    /// The memory writer probes before advancing ordinary custody.
    Memory {
        work_lease_present: bool,
        next_work_fence: u64,
    },
    /// The Mongo writer probes after staging ordinary custody.
    Mongo {
        staged_work_fence: u64,
        /// Projected match against the previous binding and ordinary work fence.
        /// A present binding with a missing or invalid projection is a mismatch.
        binding_matches: Option<bool>,
    },
}

/// Probes for an existing operation before attempting to decode its value.
/// Rule — Decode only existing custody with no binding mismatch, and start only the eligible first preparation with no binding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_probe_result(input, result)))]
pub fn workspace_probe(input: WorkspaceProbe) -> Probe {
    let (first_work_claim, binding_matches) = match input.custody {
        ProbeCustody::Memory {
            work_lease_present,
            next_work_fence,
        } => (!work_lease_present && next_work_fence == 1, None),
        ProbeCustody::Mongo {
            staged_work_fence,
            binding_matches,
        } => (staged_work_fence == 1, binding_matches),
    };
    claim::probe(Presence {
        operation_present: input.operation_present,
        first_claim: input.preparing
            && !input.resolved_commit_present
            && !input.prepare_recovery_present
            && input.attempts == 0
            && first_work_claim,
        binding_matches,
    })
}

/// Facts from a decoded incumbent and the pending Workspace claim. The caller checks its expected operation kind.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkspaceClaim<'a> {
    pub expected_kind: bool,
    pub incumbent_holder: &'a str,
    pub requesting_holder: &'a str,
    pub lease_until_ms: i64,
    pub now_ms: i64,
    pub custody: ClaimCustody,
}

/// Store policy after the probe has allowed inspection of an incumbent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaimCustody {
    Memory,
    /// A stored binding matched in the probe.
    MongoBound,
    /// An unbound incumbent must have the exact shape published by admission.
    MongoUnbound {
        executing: bool,
        /// Raw presence of the admitted fence key, including a stored null.
        admitted_fence_present: bool,
        deadline_at_ms: i64,
        /// CreateWorkspace budget from the existing operation kind table.
        budget_ms: i64,
    },
}

/// Selects one custody action. The writer applies it through its lease constructors.
/// Rule — Only matching Workspace custody can be claimed; live memory custody permits the same holder and unbound Mongo custody requires canonical admission.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_claim_result(input, result)))]
pub fn workspace_claim(input: WorkspaceClaim<'_>) -> Action {
    let live_policy = match input.custody {
        ClaimCustody::Memory => LivePolicy::ResumeSame,
        ClaimCustody::MongoBound | ClaimCustody::MongoUnbound { .. } => LivePolicy::Decline,
    };
    let action = claim::select(
        Incumbent {
            expected_kind: input.expected_kind,
            lease_until_ms: input.lease_until_ms,
            same_holder: input.incumbent_holder == input.requesting_holder,
        },
        input.now_ms,
        live_policy,
    );
    if matches!(action, Action::Decline) {
        return action;
    }

    if let ClaimCustody::MongoUnbound {
        executing,
        admitted_fence_present,
        deadline_at_ms,
        budget_ms,
    } = input.custody
    {
        if input.incumbent_holder != "workspace-admission"
            || !executing
            || admitted_fence_present
            || !matches!(deadline_at_ms.checked_sub(input.lease_until_ms), Some(delta) if delta == budget_ms)
        {
            return Action::Decline;
        }
    }
    action
}

/// Rule — Decode only a present removal lease whose binding permits it. Forward the exact decoder result.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires removal_decoder_ready(raw, binding_matches, decode),
    ensures removal_decode_result(raw, binding_matches, decode, result),
))]
pub fn decode_removal_incumbent<T: Copy, Lease, Error>(
    raw: Option<T>,
    binding_matches: Option<bool>,
    decode: impl FnOnce(T) -> Result<Lease, Error>,
) -> Result<Option<Lease>, Error> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    if binding_matches == Some(false) {
        return Ok(None);
    }
    match decode(raw) {
        Ok(lease) => Ok(Some(lease)),
        Err(error) => Err(error),
    }
}
