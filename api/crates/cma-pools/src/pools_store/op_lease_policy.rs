//! Stored field choices for a pool operation lease.

use cma_kit_mongo::integer::signed_value;
use cma_sandbox_domain::OpExecPhase;

use crate::warm_pool::PoolOpKind;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("op_lease_policy_spec.rs");

/// The field that cannot be encoded as a signed BSON integer.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PoolOpLeaseFieldError(pub &'static str);

/// Rule — Write the current fence and only a distinct admitted fence. Refuse the current fence first.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures op_lease_fences_rule(current, admitted, result),
))]
pub fn pool_op_lease_fences(
    current: u64,
    admitted: u64,
) -> Result<(i64, Option<i64>), PoolOpLeaseFieldError> {
    let current_bson = signed_value(current).ok_or(PoolOpLeaseFieldError("op_fence"))?;
    let admitted_bson = if admitted == current {
        None
    } else {
        Some(signed_value(admitted).ok_or(PoolOpLeaseFieldError("admitted_fence"))?)
    };
    Ok((current_bson, admitted_bson))
}

/// Rule — Store the exact BSON label of each pool operation kind.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures op_lease_kind_label_rule(kind, result),
))]
pub fn pool_op_kind_label(kind: PoolOpKind) -> &'static str {
    match kind {
        PoolOpKind::PrepareCandidate => "prepare_candidate",
        PoolOpKind::PromoteCandidate => "promote_candidate",
        PoolOpKind::EnsureColdPool => "ensure_cold_pool",
        PoolOpKind::ResizePool => "resize_pool",
        PoolOpKind::DrainPool => "drain_pool",
        PoolOpKind::RetirePool => "retire_pool",
    }
}

/// Rule — Keep the distinct execution and rollback phases in stored BSON.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures op_lease_phase_label_rule(phase, result),
))]
pub fn pool_op_phase_label(phase: OpExecPhase) -> &'static str {
    match phase {
        OpExecPhase::Executing => "executing",
        OpExecPhase::FencingRollback => "fencing_rollback",
    }
}
