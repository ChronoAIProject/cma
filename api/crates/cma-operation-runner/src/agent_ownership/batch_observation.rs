//! Decide whether to observe a renewal batch and how to use its readback.

use crate::ownership::lease_span_is_live;
use cma_sandbox_domain::ownership::{Membership, OwnershipError};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("batch_observation_spec.rs");

/// The legacy observation path uses a local member row whose advertised
/// limit covers the entire batch. Equality qualifies.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures batch_capacity_result(membership, local, owners, result)))]
pub fn member_has_batch_capacity(membership: &Membership, local: &str, owners: usize) -> bool {
    let mut index: usize = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= membership.members@.len(),
            forall |i: int| 0 <= i < index ==>
                !covers_batch(#[trigger] membership.members@[i], local, owners),
        decreases membership.members@.len() - index,
    ))]
    while index < membership.members.len() {
        let member = &membership.members[index];
        if member.instance_id.as_str() == local && member.max_owned_agents as usize >= owners {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum BatchReadObservation<Leases> {
    Read { leases: Leases, remaining_ns: i128 },
    StoreError(OwnershipError),
    TimedOut,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum BatchReadPlan<Leases> {
    Reconcile(Leases),
    Refuse(OwnershipError),
    Contain,
}

/// A successful read qualifies only strictly before cutoff. Preserve a
/// definitive Store error. Contain a late, unavailable or timed-out read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures batch_observation_result(observed, result)))]
pub fn batch_observation_plan<Leases>(
    observed: BatchReadObservation<Leases>,
) -> BatchReadPlan<Leases> {
    match observed {
        BatchReadObservation::Read {
            leases,
            remaining_ns,
        } if lease_span_is_live(remaining_ns) => BatchReadPlan::Reconcile(leases),
        BatchReadObservation::StoreError(error)
            if !matches!(error, OwnershipError::Unavailable(_)) =>
        {
            BatchReadPlan::Refuse(error)
        }
        _ => BatchReadPlan::Contain,
    }
}
