pub use rules::{
    admission_terms, admission_terms_result, budget_seconds_for_kind, budget_seconds_result, custody_terms,
    custody_terms_result, lease_expiry, lease_expiry_result, next_fence, next_fence_result,
    origin_fence, origin_fence_result, renewed_expiry, renewed_expiry_result, same_renewal,
    same_renewal_result,
};

verus! {

// The complete stored record. Origin presence is significant, including when
// an explicit origin equals the current write fence.
pub closed spec fn lease_facts(lease: &ActiveOpLease)
    -> (Seq<char>, MajorOpKind, u64, Option<u64>, Seq<char>, i64, i64, OpExecPhase)
{
    (lease.op_id@, lease.op_kind, lease.op_fence, lease.admitted_fence,
        lease.owner_member@, lease.lease_until_ms, lease.deadline_at_ms, lease.phase)
}

pub open spec fn exact_lease_equality_rule(left: &ActiveOpLease, right: &ActiveOpLease, equal: bool) -> bool {
    equal == (lease_facts(left) == lease_facts(right))
}

pub open spec fn exact_lease_copy_rule(source: &ActiveOpLease, copied: &ActiveOpLease) -> bool {
    lease_facts(source) == lease_facts(copied)
}

pub open spec fn replacement_text(replacement: Option<String>) -> Option<Seq<char>> {
    match replacement { Some(member) => Some(member@), None => None }
}

pub open spec fn lease_successor_rule(
    previous: Option<&ActiveOpLease>, op: Seq<char>, kind: MajorOpKind,
    member: Seq<char>, now: i64, result: Option<ActiveOpLease>,
) -> bool {
    let prior = match previous {
        Some(previous) => Some((lease_facts(previous).0, lease_facts(previous).2)),
        None => None,
    };
    match result {
        None => rules::admission_terms_text(prior, op, kind, member, now, None),
        Some(lease) => {
            let facts = lease_facts(&lease);
            &&& rules::admission_terms_text(prior, op, kind, member, now, Some((facts.2, facts.5, facts.6)))
            &&& facts.0 == op && facts.1 == kind && facts.3 is None
            &&& facts.4 == member && facts.7 is Executing
        },
    }
}

pub open spec fn lease_admission_matches_rule(
    previous: Option<&ActiveOpLease>, candidate: &ActiveOpLease, kind: MajorOpKind, result: bool,
) -> bool {
    let facts = lease_facts(candidate);
    let admitted = facts.5 as int - 5000;
    result <==> {
        &&& admitted >= 0
        &&& lease_successor_rule(previous, facts.0, kind, facts.4, admitted as i64, Some(*candidate))
    }
}

pub open spec fn lease_renew_rule(incumbent: &ActiveOpLease, now: i64, result: Option<ActiveOpLease>) -> bool {
    let old = lease_facts(incumbent);
    match result {
        None => renewed_expiry_result(old.5, now, None),
        Some(lease) => {
            let new = lease_facts(&lease);
            &&& renewed_expiry_result(old.5, now, Some(new.5))
            &&& new.0 == old.0 && new.1 == old.1 && new.2 == old.2 && new.3 == old.3
            &&& new.4 == old.4 && new.6 == old.6 && new.7 == old.7
        },
    }
}

pub open spec fn lease_origin_rule(incumbent: &ActiveOpLease, fence: u64) -> bool {
    let old = lease_facts(incumbent);
    origin_fence_result(old.3, old.2, fence)
}

pub open spec fn lease_custody_rule(
    incumbent: &ActiveOpLease, replacement: Option<Seq<char>>, now: i64,
    result: Option<ActiveOpLease>,
) -> bool {
    let old = lease_facts(incumbent);
    match result {
        None => rules::custody_terms_text(old.4, replacement, old.2, old.5, now, None),
        Some(lease) => {
            let new = lease_facts(&lease);
            &&& rules::custody_terms_text(old.4, replacement, old.2, old.5, now, Some((new.2, new.5)))
            &&& new.0 == old.0 && new.1 == old.1 && new.6 == old.6 && new.7 == old.7
            &&& new.3 is Some && lease_origin_rule(incumbent, new.3->Some_0)
            &&& new.4 == match replacement { Some(owner) => owner, None => old.4 }
        },
    }
}

pub open spec fn lease_takeover_rule(incumbent: &ActiveOpLease, member: Seq<char>, now: i64, result: Option<ActiveOpLease>) -> bool {
    lease_custody_rule(incumbent, Some(member), now, result)
}

pub open spec fn lease_reacquire_rule(incumbent: &ActiveOpLease, now: i64, result: Option<ActiveOpLease>) -> bool {
    lease_custody_rule(incumbent, None, now, result)
}

pub open spec fn lease_renews_rule(earlier: &ActiveOpLease, incumbent: &ActiveOpLease, result: bool) -> bool {
    let old = lease_facts(earlier);
    let new = lease_facts(incumbent);
    result == (new.0 == old.0 && new.1 == old.1 && new.2 == old.2 && new.3 == old.3
        && new.4 == old.4 && new.5 >= old.5 && new.6 == old.6 && new.7 == old.7)
}

pub open spec fn lease_rollback_confirmation_rule(
    earlier: &ActiveOpLease, received: &ActiveOpLease, result: bool,
) -> bool {
    let old = lease_facts(earlier);
    let new = lease_facts(received);
    result == (old.7 is Executing && new.7 is FencingRollback
        && (new.0, new.1, new.2, new.3, new.4, new.6) == (old.0, old.1, old.2, old.3, old.4, old.6)
        && new.5 >= old.5)
}

pub open spec fn lease_identity_rule(incumbent: &ActiveOpLease, parts: rules::LeaseIdentity<'_>) -> bool {
    let stored = lease_facts(incumbent);
    parts.0@ == stored.0 && parts.1 == stored.1 && parts.2 == stored.2 && parts.3 == stored.3
        && parts.4@ == stored.4 && parts.5 == stored.6 && parts.6 == stored.7
}

pub open spec fn lease_observation_rule(lease: &ActiveOpLease, observation: LeaseObservation<'_>) -> bool {
    let f = lease_facts(lease);
    observation.id@ == f.0 && observation.kind == f.1 && observation.fence == f.2
        && observation.owner@ == f.4 && observation.until_ms == f.5
        && observation.deadline_ms == f.6 && observation.phase == f.7
        && lease_origin_rule(lease, observation.origin)
}

pub open spec fn removal_parts_result(
    tag: &str,
    suffix: &[u8],
    decimal: Option<u64>,
    result: Option<RemovalIdentity>,
) -> bool {
    let canonical = suffix@.len() > 0 && suffix@[0] != 48 && suffix@[0] != 43;
    let revision = tag@ == "remove"@;
    let predecessor = tag@ == "remove-after"@;
    &&& (result is Some <==> canonical && decimal is Some && (revision || predecessor))
    &&& (result is Some ==> match result->Some_0 {
        RemovalIdentity::Revision(number) => revision && decimal == Some(number),
        RemovalIdentity::PredecessorFence(number) => predecessor && decimal == Some(number),
    })
}

pub open spec fn valid_removal_rule(
    status: crate::status::WorkspaceStatus,
    revision: u64,
    lease: &ActiveOpLease,
    identity: Option<RemovalIdentity>,
    result: bool,
) -> bool {
    let f = lease_facts(lease);
    let origin = f.3.unwrap_or(f.2);
    let matches_identity = match identity {
        Some(RemovalIdentity::Revision(admitted)) => revision >= admitted,
        Some(RemovalIdentity::PredecessorFence(previous)) => origin as int == previous as int + 1,
        None => false,
    };
    result == (matches_identity && status is Removing && f.1 is RemoveWorkspace
        && f.4.len() > 0 && 1 <= origin <= f.2)
}

}
