//! Admission and replay decisions from a pool claim cleanup guard.

use cma_types::OutboxStatus;

use crate::{
    claim_cleanup_policy::cleanup_pool_id_valid,
    warm_pool::{
        decide_admission, WarmPoolAdmissionDecision, WarmPoolAdmissionRequest,
        WarmPoolAdmissionState, WarmPoolMode, WarmPoolStatus, SYSTEM_WARM_POOL_OWNER_ID,
    },
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("claim_custody_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PoolClaimCustodyDecision {
    Admit,
    Replay,
    ReadAdoption,
    Mismatch,
    Closed,
}

/// None means this transaction inserted the guard. An adoption observation
/// comes from the exact settled guard, after the rule requests that read.
/// Rule — Admit fresh custody or route exact durable replay and refusals.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures pool_claim_custody_rule(existing_guard, lease_held, adoption, result),
))]
pub fn plan_pool_claim_custody(
    existing_guard: Option<OutboxStatus>,
    lease_held: bool,
    adoption: Option<bool>,
) -> PoolClaimCustodyDecision {
    use PoolClaimCustodyDecision::*;

    match existing_guard {
        None if lease_held => Replay,
        None => Admit,
        Some(OutboxStatus::GuardPending) if lease_held => Replay,
        Some(OutboxStatus::GuardPending) => Mismatch,
        Some(OutboxStatus::Settled) if !lease_held => match adoption {
            Some(true) => Replay,
            Some(false) => Closed,
            None => ReadAdoption,
        },
        Some(OutboxStatus::Pending | OutboxStatus::Settled | OutboxStatus::DeadLetter) => Closed,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const POOL_CLAIM_ADOPTED_EVIDENCE: &str = "pool_claim_adopted";

/// Only the same settled debt with the original adoption evidence grants replay.
/// Rule — Require the same debt, settled status and exact adoption evidence for replay.
#[cfg_attr(verus_keep_ghost, verus_spec(adopted =>
    ensures pool_claim_adopted_evidence_rule(debt_key, observed_key, status, evidence, adopted),
))]
pub fn pool_claim_adopted_evidence(
    debt_key: &str,
    observed_key: Option<&str>,
    status: Option<&str>,
    evidence: Option<&str>,
) -> bool {
    matches!(observed_key, Some(key) if key == debt_key)
        && matches!(status, Some(status) if status == "settled")
        && matches!(evidence, Some(evidence) if evidence == POOL_CLAIM_ADOPTED_EVIDENCE)
}

/// Rule — The guard belongs to the requested claim and any supplied authority pool.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures pool_claim_adoption_identity_rule(claim_key, authority_pool, stored_claim_key, stored_pool, matches),
))]
pub fn pool_claim_adoption_matches(
    claim_key: &str,
    authority_pool: Option<&str>,
    stored_claim_key: &str,
    stored_pool: &str,
) -> bool {
    if claim_key != stored_claim_key {
        return false;
    }
    match authority_pool {
        Some(pool) => pool == stored_pool,
        None => true,
    }
}

/// Plain request and origin facts for a speculative pool claim transaction.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct FastPoolClaimInput<'a> {
    pub resource_sandbox: Option<&'a str>,
    pub sandbox_id: &'a str,
    pub owner_id: &'a str,
    pub op_id: &'a str,
    pub claim_key: &'a str,
    pub pool_id: &'a str,
    pub claim_name: &'a str,
    pub op_fence: u64,
    pub write_fence: u64,
    pub prepared_refill: bool,
}

/// Validate the complete fast-path input and return its exact signed fence.
/// Rule — Bind the fast claim to the actual Sandbox, fenced origin and exact accepted identifier fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures fast_pool_claim_rule(input, result),
))]
pub fn admit_fast_pool_claim(input: &FastPoolClaimInput<'_>) -> Option<i64> {
    if !matches!(input.resource_sandbox, Some(resource) if resource == input.sandbox_id)
        || input.op_fence == 0
        || input.write_fence < input.op_fence
        || input.write_fence > i64::MAX as u64
        || (input.prepared_refill && input.owner_id != SYSTEM_WARM_POOL_OWNER_ID)
    {
        return None;
    }
    if !cleanup_pool_id_valid(input.sandbox_id)
        || !cleanup_pool_id_valid(input.owner_id)
        || !cleanup_pool_id_valid(input.op_id)
        || !cleanup_pool_id_valid(input.claim_key)
        || !cleanup_pool_id_valid(input.pool_id)
        || !cleanup_pool_id_valid(input.claim_name)
    {
        return None;
    }
    Some(input.op_fence as i64)
}

/// The lane observation for a preparing default. A missing row has neither ID.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum ClaimBootstrapLane<'a> {
    Unread,
    Observed {
        active_default: Option<&'a str>,
        candidate: Option<&'a str>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimTargetAdmission {
    Refuse,
    ReadBootstrapLane,
    IncrementActive,
    PromoteBootstrap,
}

/// Choose the next step after the claim custody gate admits a new lease.
/// Rule — Choose the existing active write or exact bootstrap read and promotion for a fresh claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures claim_target_admission_rule(
        pool_id, mode, status, replicas, prepared_refill, allow_cold_fallback, lane, result,
    ),
))]
pub fn plan_claim_target_admission(
    pool_id: &str,
    mode: WarmPoolMode,
    status: WarmPoolStatus,
    replicas: u32,
    prepared_refill: bool,
    allow_cold_fallback: bool,
    lane: ClaimBootstrapLane<'_>,
) -> ClaimTargetAdmission {
    let writable = match mode {
        WarmPoolMode::LaneDefault => replicas > 0,
        WarmPoolMode::OnDemandCold => !prepared_refill,
        WarmPoolMode::OperatorCustom => false,
    };
    if !writable {
        return ClaimTargetAdmission::Refuse;
    }

    let mut state = WarmPoolAdmissionState::new(status, mode);
    state.allow_cold_fallback_activation = allow_cold_fallback;
    if matches!(mode, WarmPoolMode::LaneDefault) && matches!(status, WarmPoolStatus::Preparing) {
        let ClaimBootstrapLane::Observed {
            active_default,
            candidate,
        } = lane
        else {
            return ClaimTargetAdmission::ReadBootstrapLane;
        };
        state.is_sole_bootstrap_default = active_default.is_none()
            && match candidate {
                None => true,
                Some(id) => id == pool_id,
            };
    }

    match decide_admission(state, WarmPoolAdmissionRequest::Claim) {
        WarmPoolAdmissionDecision::Admit => ClaimTargetAdmission::IncrementActive,
        WarmPoolAdmissionDecision::PromoteToActiveAndAdmit => {
            ClaimTargetAdmission::PromoteBootstrap
        }
        _ => ClaimTargetAdmission::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
const CLAIM_NAME_PREFIX: &str = "cma-claim-";

/// Project either stored claim-name spelling to its Kubernetes name.
/// Rule — Normalize the exact legacy and prefixed claim-name spellings.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures normalized_pool_claim_name_rule(raw, result),
))]
pub fn normalize_pool_claim_name(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let prefix = CLAIM_NAME_PREFIX.as_bytes();
    if bytes.len() >= prefix.len() {
        let mut index = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant index <= prefix@.len(),
                prefix@.len() <= bytes@.len(),
                bytes@ == raw.spec_bytes(),
                prefix@ == CLAIM_NAME_PREFIX.spec_bytes(),
                forall |i: int| 0 <= i < index ==> #[trigger] bytes@[i] == prefix@[i],
            decreases prefix@.len() - index,
        ))]
        while index < prefix.len() && bytes[index] == prefix[index] {
            index += 1;
        }
        if index == prefix.len() {
            return raw.to_owned();
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(bytes@[index as int] != prefix@[index as int]); }
    }
    let mut name = CLAIM_NAME_PREFIX.to_owned();
    name.push_str(raw);
    name
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PoolClaimIdentity<'a> {
    pub pool_id: &'a str,
    pub sandbox_id: &'a str,
    pub claim_name: &'a str,
    pub owner_id: &'a str,
    pub op_id: &'a str,
    pub origin_fence: u64,
}

/// Replay a claim lease only for the original identity and operation fence.
/// Rule — Require the original pool, Sandbox, normalized provider name, owner and operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures pool_claim_replay_identity_rule(stored, requested, result),
))]
pub fn pool_claim_replay_matches(
    stored: PoolClaimIdentity<'_>,
    requested: PoolClaimIdentity<'_>,
) -> bool {
    stored.pool_id == requested.pool_id
        && stored.sandbox_id == requested.sandbox_id
        && normalize_pool_claim_name(stored.claim_name).as_str() == requested.claim_name
        && stored.owner_id == requested.owner_id
        && stored.op_id == requested.op_id
        && stored.origin_fence == requested.origin_fence
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum PoolClaimParentWrite {
    Guard,
    Adopt,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum PoolClaimParentReceipt {
    Applied,
    StaleFence,
    Superseded,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum PoolClaimFenceReadback {
    Current,
    StaleFence,
    Superseded,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PoolClaimParentDecision {
    Accept,
    RefuseStaleFence,
    RefuseSuperseded,
    ReadFence,
}

/// Keep the outcome of the actual parent write and refine only the guard's superseded result.
/// Rule — Only a superseded guard may recheck the parent fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures pool_claim_parent_receipt_rule(write, receipt, fence, result),
))]
pub fn plan_pool_claim_parent_receipt(
    write: PoolClaimParentWrite,
    receipt: PoolClaimParentReceipt,
    fence: Option<PoolClaimFenceReadback>,
) -> PoolClaimParentDecision {
    use PoolClaimParentDecision::*;
    match receipt {
        PoolClaimParentReceipt::Applied => Accept,
        PoolClaimParentReceipt::StaleFence => RefuseStaleFence,
        PoolClaimParentReceipt::Superseded => match write {
            PoolClaimParentWrite::Adopt => RefuseSuperseded,
            PoolClaimParentWrite::Guard => match fence {
                None => ReadFence,
                Some(PoolClaimFenceReadback::StaleFence) => RefuseStaleFence,
                Some(_) => RefuseSuperseded,
            },
        },
    }
}
