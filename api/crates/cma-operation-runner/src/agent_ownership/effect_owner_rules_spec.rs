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

pub open spec fn owned_work_result(
    owner: &str, instance: &str, same_epoch: bool, claim_runs: bool, work: DiscoveredWork,
) -> bool {
    &&& (work is ForeignOwner <==> owner@ != instance@)
    &&& (work is ActiveClaim <==> owner@ == instance@ && same_epoch && claim_runs)
    &&& !(work is AssignedElsewhere)
}

pub open spec fn unowned_work_result(
    preferred: Option<&str>, instance: &str, can_claim: bool, owned_last: bool, is_full: bool, work: DiscoveredWork,
) -> bool {
    let own = preferred matches Some(preferred) && preferred@ == instance@;
    &&& (work is Take <==> own && (can_claim || (owned_last && is_full)))
    &&& (work is Take || work is AssignedElsewhere)
}

} // verus!
