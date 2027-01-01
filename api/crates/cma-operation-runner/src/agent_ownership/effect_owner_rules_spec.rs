verus! {

pub open spec fn owner_covers_result(owned: Option<&str>, agent: &str, covers: bool) -> bool {
    covers <==> (owned matches Some(owned) && owned@ == agent@)
}

pub open spec fn authority_state_result(
    owned: Option<&str>, agent: &str, current: bool, state: AuthorityState,
) -> bool {
    let own = owned matches Some(owned) && owned@ == agent@;
    &&& (state is Current <==> own && current)
    &&& (state is Revoked <==> own && !current)
}

pub open spec fn effect_permit_result(member: &str, admitted: Option<&str>, needed: bool) -> bool {
    needed <==> member@.len() > 0 && (admitted matches Some(own) && own@ != member@)
}

pub open spec fn missing_permit_result(
    member: &str, admitted: Option<&str>, held: bool, missing: bool,
) -> bool {
    missing <==> member@.len() > 0 && admitted is Some && !held
}

pub open spec fn work_epoch_result(stored: Option<i64>, epoch: u64, same: bool) -> bool {
    same <==> (stored matches Some(stored) && stored == epoch)
}

pub open spec fn live_owner_result(expires_at_ms: Option<i64>, now_ms: i64, live: bool) -> bool {
    live <==> (expires_at_ms matches Some(expires_at_ms) && expires_at_ms > now_ms)
}

pub open spec fn discovery_live_owner_result(
    owner: Option<&OwnershipLease>, now_ms: i64, result: Option<&OwnershipLease>,
) -> bool {
    &&& (result is Some <==> (owner matches Some(lease) && now_ms < lease.expires_at_ms))
    &&& (result matches Some(lease) ==> owner == Some(lease))
}

pub open spec fn discovered_candidate_result<Candidate>(
    work: DiscoveredWork, candidate: Candidate, result: Option<Candidate>,
) -> bool {
    &&& (result is Some <==> work is Take)
    &&& (result matches Some(accepted) ==> accepted == candidate)
}

pub open spec fn claim_runs(claimed_until: Option<&str>, now: &str) -> bool {
    use vstd::utf8::encode_utf8;
    claimed_until matches Some(until) && crate::writer::lexically_before(encode_utf8(now@), encode_utf8(until@))
}

pub open spec fn owned_work_result(
    owner: &str, instance: &str, stored_epoch: Option<i64>, epoch: u64, claimed_until: Option<&str>, now: &str,
    work: DiscoveredWork,
) -> bool {
    let own = owner@ == instance@;
    &&& (work is ForeignOwner <==> !own)
    &&& (work is ActiveClaim <==> own && (stored_epoch matches Some(stored) && stored == epoch) && claim_runs(claimed_until, now))
    &&& !(work is AssignedElsewhere)
}

pub open spec fn unowned_work_result(
    preferred: Option<&Member>, instance: &str, now_ms: i64, prior: Option<&str>, work: DiscoveredWork,
) -> bool {
    let own = preferred matches Some(member) && member.instance_id@ == instance@;
    let can_claim = preferred matches Some(member) && cma_sandbox_domain::ownership::member_claim_result(member, now_ms, true);
    let is_full = preferred matches Some(member) && member.owned_agents == member.max_owned_agents;
    let owned_last = prior matches Some(prior) && prior@ == instance@;
    &&& (work is Take <==> own && (can_claim || (owned_last && is_full)))
    &&& (work is Take || work is AssignedElsewhere)
}

pub open spec fn owned_effect_permit_result(
    owned: Option<&str>, agent: &str, member: &str, admitted: Option<&str>, holds: bool,
) -> bool {
    holds <==> (owned matches Some(owned) && owned@ == agent@) && member@.len() > 0 && (admitted matches Some(own) && own@ != member@)
}

} // verus!
