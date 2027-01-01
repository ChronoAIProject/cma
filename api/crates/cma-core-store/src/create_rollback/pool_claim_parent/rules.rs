//! Exact Sandbox parent filter and update projections for pool rollback.

use cma_sandbox_domain::OpExecPhase;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RollbackParentPreparation<'a, C, G> {
    pub context: &'a C,
    pub guard: &'a G,
    pub status: &'static str,
    pub phase: OpExecPhase,
    pub require_live_lease: bool,
}

/// Rule — Prepare the live provisioning parent in rollback fencing and encode the original guard.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures rollback_parent_preparation_rule(context, guard, &plan)))]
pub fn rollback_parent_preparation<'a, C, G>(
    context: &'a C,
    guard: &'a G,
) -> RollbackParentPreparation<'a, C, G> {
    RollbackParentPreparation {
        context,
        guard,
        status: "provisioning",
        phase: OpExecPhase::FencingRollback,
        require_live_lease: true,
    }
}

/// Preserve a phase refusal or encode the original guard after a successful phase read.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires prepare_rollback_documents_one_answer(phase, guard, encode_guard),
    ensures rollback_parent_documents_rule(phase, guard, encode_guard, result)
))]
pub fn prepare_rollback_documents<G, E, D>(
    phase: Result<D, E>,
    guard: &G,
    encode_guard: impl FnOnce(&G) -> Result<D, E>,
) -> Result<(D, D), E> {
    let phase = phase?;
    let guard = encode_guard(guard)?;
    Ok((phase, guard))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MissingOrExactGuard<'a, D> {
    pub path: &'static str,
    pub absent_type: &'static str,
    pub exact: &'a D,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ApplicableRollbackParent<'a, D> {
    pub phase: &'a D,
    pub absent_authority: &'static str,
    pub missing_or_exact: MissingOrExactGuard<'a, D>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RollbackParentWrite<'a, D> {
    pub sandbox_id: &'a str,
    pub fence: u64,
    pub status: &'static str,
    pub applicable: ApplicableRollbackParent<'a, D>,
    pub timestamp_field: &'static str,
    pub timestamp: i64,
}

/// Rule — Fence the original provisioning Sandbox before allowing rollback debt activation.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures rollback_parent_write_rule(sandbox_id, fence, phase, guard, at_ms, &plan)))]
pub fn rollback_parent_write<'a, D>(
    sandbox_id: &'a str,
    fence: u64,
    phase: &'a D,
    guard: &'a D,
    at_ms: i64,
) -> RollbackParentWrite<'a, D> {
    RollbackParentWrite {
        sandbox_id,
        fence,
        status: "provisioning",
        applicable: ApplicableRollbackParent {
            phase,
            absent_authority: "warm_pool_v2_detached_authority",
            missing_or_exact: MissingOrExactGuard {
                path: "$warm_pool_v2_claim_guard",
                absent_type: "missing",
                exact: guard,
            },
        },
        timestamp_field: "warm_pool_v2_claim_guard_fenced_at_ms",
        timestamp: at_ms,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct UnsentOrCompletedClaim {
    pub absent_post: &'static str,
    pub status_field: &'static str,
    pub live_status: &'static str,
    pub phase_field: &'static str,
    pub live_phase: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct UnsentClaimWrite<'a> {
    pub id_field: &'static str,
    pub sandbox_id: &'a str,
    pub absent_post_and_inactive: UnsentOrCompletedClaim,
    pub timestamp_field: &'static str,
    pub timestamp: i64,
}

/// Rule — Fence unsent settlement on the original Sandbox with no Claim POST outside executing provisioning.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures unsent_claim_write_rule(sandbox_id, at_ms, &plan)))]
pub fn unsent_claim_write(sandbox_id: &str, at_ms: i64) -> UnsentClaimWrite<'_> {
    UnsentClaimWrite {
        id_field: "_id",
        sandbox_id,
        absent_post_and_inactive: UnsentOrCompletedClaim {
            absent_post: "op_create_provider_posts.claim",
            status_field: "status",
            live_status: "provisioning",
            phase_field: "op_lease.phase",
            live_phase: "executing",
        },
        timestamp_field: "warm_pool_v2_claim_unsent_settled_at_ms",
        timestamp: at_ms,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct FinalityParentRead<'a> {
    pub id_field: &'static str,
    pub sandbox_id: &'a str,
    pub fields: [&'static str; 5],
    pub include: i32,
}

/// Rule — Read the requested Sandbox only, with the five stored facts that pool finality needs.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures finality_parent_read_rule(sandbox_id, &plan)))]
pub fn finality_parent_read(sandbox_id: &str) -> FinalityParentRead<'_> {
    FinalityParentRead {
        id_field: "_id",
        sandbox_id,
        fields: [
            "status",
            "op_lease",
            "op_create_allocation_dispatch",
            "op_create_provider_posts.claim",
            "warm_pool_v2_claim_guard",
        ],
        include: 1,
    }
}
