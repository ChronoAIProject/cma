verus! {

pub open spec fn wait_retry_authority_rule(current: bool, member: &str, holder: &str, held: bool) -> bool {
    held <==> current && member@ == holder@
}

pub open spec fn wait_retry_agent_rule(placed: Option<&str>, agent: &str, same: bool) -> bool {
    same <==> (placed matches Some(placed) && placed@ == agent@)
}

pub open spec fn wait_retry_placement_rule(member: &str, revision: u64, holder: &str, placement: Option<u64>) -> bool {
    placement == if member@ == holder@ { Some(revision) } else { None }
}

pub open spec fn work_startup_row_rule(operation: Option<&str>, starts: bool) -> bool {
    starts <==> (operation matches Some(operation) && operation@ == "start_agent"@)
}

pub open spec fn work_parked_rule(named: bool, active: bool, holds: bool) -> bool {
    holds <==> active && named
}

pub open spec fn work_retired_adoption_rule(retired: bool, adoption: bool, again: bool) -> bool {
    again <==> retired && adoption
}

#[verifier::prophetic]
pub open spec fn work_lease_held_rule<T, F: FnOnce(&T, &T) -> bool>(
    until: Option<&T>, now: &T, later: F, held: bool,
) -> bool {
    match until {
        None => !held,
        Some(until) => if held {
            later.ensures((until, now), true)
        } else {
            later.ensures((until, now), false)
        },
    }
}

pub open spec fn work_claimable_rule(status: AgentStatus, stop_requested: bool, skill_due: bool, claims: bool) -> bool {
    claims <==> status is Ready && !stop_requested && skill_due
}

pub open spec fn work_claim_revision_rule(revision: u64, next: Option<u64>) -> bool {
    match next {
        Some(next) => next as int == revision + 1,
        None => revision == u64::MAX,
    }
}

#[verifier::prophetic]
pub open spec fn work_claim_end_rule<E, F: FnOnce(&E) -> bool>(
    written: Result<bool, E>, conflicts: F, end: ClaimEnd<E>,
) -> bool {
    match written {
        Ok(written) => end == if written { ClaimEnd::<E>::Claimed } else { ClaimEnd::<E>::Refused },
        Err(error) => match end {
            ClaimEnd::Again => conflicts.ensures((&error,), true),
            ClaimEnd::Failed(kept) => kept == error && conflicts.ensures((&error,), false),
            _ => false,
        },
    }
}

}
