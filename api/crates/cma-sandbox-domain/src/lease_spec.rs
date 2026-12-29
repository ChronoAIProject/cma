pub use rules::{
    admission_terms, admission_terms_result, budget_seconds, budget_seconds_result, custody_terms,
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

pub closed spec fn lease_identity_rule(incumbent: &ActiveOpLease, parts: rules::LeaseIdentity<'_>) -> bool {
    let stored = lease_facts(incumbent);
    parts.0@ == stored.0 && parts.1 == stored.1 && parts.2 == stored.2 && parts.3 == stored.3
        && parts.4@ == stored.4 && parts.5 == stored.6 && parts.6 == stored.7
}

}
