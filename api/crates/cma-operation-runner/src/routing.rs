//! Decisions on confirmed Agent Manager membership and local shard authority.

use crate::ownership::{acquisition_placement_matches, AcquisitionPlacement, OwnerIdentity};
use cma_sandbox_domain::{
    ownership::{Member, Membership, OwnershipError, PROTOCOL_VERSION},
    placement::WorkScope,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("routing_spec.rs");

/// Rule — A takeover scope needs the current protocol, a member identity, and the Sandbox shard.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures takeover_scope_result(scope, shard, result)))]
pub fn takeover_scope_contains(scope: &WorkScope<'_>, shard: u16) -> bool {
    scope.protocol == PROTOCOL_VERSION
        && !scope.member_instance_id.is_empty()
        && scope.accepts_placement(scope.placement_revision, shard, shard)
}

/// Rule — Renewal may continue only in the pinned member's exact takeover placement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures renewal_scope_result(scope, pinned_member, pinned_revision, shard, result)))]
pub fn renewal_scope_matches(
    scope: &WorkScope<'_>,
    pinned_member: &str,
    pinned_revision: u64,
    shard: u16,
) -> bool {
    scope.member_instance_id == pinned_member
        && scope.placement_revision == pinned_revision
        && takeover_scope_contains(scope, shard)
}

/// Rule — Grant readback requires the original member and protocol, at the same assigned revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures grant_scope_result(expected, current, shard, result)))]
pub fn grant_scope_matches(expected: &WorkScope<'_>, current: &WorkScope<'_>, shard: u16) -> bool {
    current.member_instance_id == expected.member_instance_id
        && current.protocol == expected.protocol
        && current.accepts_placement(expected.placement_revision, shard, shard)
}

/// Rule — Acquired Agent custody must bind the discovered Agent and Sandbox to the scoped member and protocol.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures acquired_agent_custody_result(requested, captured, owner, scope, accepted)))]
pub fn acquired_agent_custody_matches(
    requested: AcquisitionPlacement<'_>,
    captured: Option<AcquisitionPlacement<'_>>,
    owner: OwnerIdentity<'_>,
    scope: &WorkScope<'_>,
) -> bool {
    acquisition_placement_matches(requested, captured)
        && owner.agent_id == requested.agent.as_str()
        && owner.instance_id == scope.member_instance_id
        && owner.protocol == scope.protocol
}

/// Rule — Running work keeps placement while the current scope assigns its
/// canonical shard to the lease member, including after a placement revision change.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures running_placement_result(scope, member, recorded_shard, canonical_shard, result)))]
pub fn running_placement_holds(
    scope: &WorkScope<'_>,
    member: &str,
    recorded_shard: u16,
    canonical_shard: u16,
) -> bool {
    scope.member_instance_id == member
        && scope.accepts_placement(scope.placement_revision, recorded_shard, canonical_shard)
}

/// Rule — The current scope must assign the Agent's canonical shard to its owner under the same protocol.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures running_agent_custody_result(scope, owner, recorded_shard, canonical_shard, accepted)))]
pub fn running_agent_custody_matches(
    scope: &WorkScope<'_>,
    owner: OwnerIdentity<'_>,
    recorded_shard: u16,
    canonical_shard: u16,
) -> bool {
    scope.protocol == owner.protocol
        && running_placement_holds(scope, owner.instance_id, recorded_shard, canonical_shard)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Publication {
    Refuse,
    Keep,
    Apply,
}

/// Rule — A draining router refuses every sample. An exact repeat keeps the existing view. Other samples must advance sequence without regressing generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures membership_publication_result(draining, prior, sequence, generation, result)))]
pub fn membership_publication(
    draining: bool,
    prior: Option<(u64, u64)>,
    sequence: u64,
    generation: u64,
) -> Publication {
    if draining {
        return Publication::Refuse;
    }
    if let Some((previous_sequence, previous_generation)) = prior {
        if (sequence, generation) == (previous_sequence, previous_generation) {
            return Publication::Keep;
        }
        if sequence <= previous_sequence || generation < previous_generation {
            return Publication::Refuse;
        }
    }
    Publication::Apply
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TopologyPlan {
    Refuse,
    Rebuild,
    Reuse { revised: bool },
}

/// Rule — Keep assignments for the same ordered member identities. A changed topology requires a different generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures topology_plan_result(previous, current@, previous_generation, generation, result)))]
pub fn topology_plan(
    previous: Option<&[Member]>,
    current: &[Member],
    previous_generation: u64,
    generation: u64,
) -> TopologyPlan {
    let Some(old) = previous else {
        return TopologyPlan::Rebuild;
    };
    let revised = generation != previous_generation;
    let changed_identities = if revised {
        TopologyPlan::Rebuild
    } else {
        TopologyPlan::Refuse
    };
    if old.len() != current.len() {
        return changed_identities;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= old.len(), old.len() == current.len(), previous == Some(old),
            forall|i: int| 0 <= i < index ==>
                (#[trigger] old@[i]).instance_id@ == current@[i].instance_id@,
        decreases old.len() - index,
    ))]
    while index < old.len()
        && old[index].instance_id.as_str() == current[index].instance_id.as_str()
    {
        index += 1;
    }
    if index == old.len() {
        TopologyPlan::Reuse { revised }
    } else {
        changed_identities
    }
}

/// Rule — A local snapshot refresh can only advance an assigned view within the same topology generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_publication_result(assigned, published_sequence, published_generation, sequence, generation, result)))]
pub fn snapshot_publication(
    assigned: bool,
    published_sequence: u64,
    published_generation: u64,
    sequence: u64,
    generation: u64,
) -> Publication {
    if !assigned || generation != published_generation || sequence < published_sequence {
        Publication::Refuse
    } else if sequence == published_sequence {
        Publication::Keep
    } else {
        Publication::Apply
    }
}

/// Rule — Wake lifecycle work once for each newer local routing generation while the coordinator is ready.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_wake_result(ready, assigned, delivered, generation, result)))]
pub fn lifecycle_wake_generation(
    ready: bool,
    assigned: bool,
    delivered: Option<u64>,
    generation: u64,
) -> Option<u64> {
    if !ready || !assigned || matches!(delivered, Some(seen) if seen >= generation) {
        return None;
    }
    Some(generation)
}

// formal: blocked — Rust slice sorting and string ordering are library calls. Check protocol compatibility before sorting, then use the proved selection over the ordered observations. | routing_cases::eligibility_checks_protocol_before_sorting_and_ignores_claim_capacity
pub fn eligible_members(membership: &Membership) -> Result<Vec<&Member>, OwnershipError> {
    membership.require_compatible()?;
    let mut ordered: Vec<_> = membership.members.iter().collect();
    ordered.sort_unstable_by(|left, right| left.instance_id.cmp(&right.instance_id));
    select_routing_members(&ordered, membership.now_ms)
        .ok_or_else(|| OwnershipError::Invalid("invalid or duplicate membership identity".into()))
}

/// Rule — Reject any empty or repeated adjacent identity in the ordered input. On success, return exactly the live non-draining members in that order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures routing_members_result(ordered@, now_ms, result)))]
pub fn select_routing_members<'a>(ordered: &[&'a Member], now_ms: i64) -> Option<Vec<&'a Member>> {
    let mut index = 0;
    let mut selected = Vec::new();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= ordered.len(),
            forall|i: int| 0 <= i < index ==> usable_identity_at(ordered@, i),
            selected@ == selected_prefix(ordered@, now_ms, index as nat),
        decreases ordered.len() - index,
    ))]
    while index < ordered.len() {
        let member = ordered[index];
        if !valid_routing_identity(ordered, index) {
            return None;
        }
        if member.is_live(now_ms) && !member.draining {
            selected.push(member);
        }
        index += 1;
    }
    Some(selected)
}

/// Rule — A selected member must exist, have a nonempty identity and differ from its predecessor.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures routing_identity_result(ordered@, index, result),
))]
pub fn valid_routing_identity(ordered: &[&Member], index: usize) -> bool {
    if index >= ordered.len() {
        return false;
    }
    let identity = ordered[index].instance_id.as_str();
    !identity.is_empty() && (index == 0 || ordered[index - 1].instance_id.as_str() != identity)
}

/// Rule — Only the present first local rank can perform rank-zero work.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rank_zero_result(local_rank, result)))]
pub fn is_rank_zero(local_rank: Option<usize>) -> bool {
    matches!(local_rank, Some(0))
}

/// Rule — A scope comes from the member at the selected local rank, with the supplied buckets and revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures work_scope_result(members@, local_rank, buckets@, placement_revision, result)))]
pub fn work_scope<'a>(
    members: &'a [Member],
    local_rank: Option<usize>,
    buckets: &'a [u16],
    placement_revision: u64,
) -> Option<WorkScope<'a>> {
    let rank = local_rank?;
    if rank >= members.len() {
        return None;
    }
    let member = &members[rank];
    Some(WorkScope {
        member_instance_id: member.instance_id.as_str(),
        protocol: member.protocol,
        buckets,
        placement_revision,
    })
}
