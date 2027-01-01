verus! {
/// The member may be a separate one.
#[verifier::prophetic]
pub open spec fn member_separate<'a, F: FnOnce(&'a str) -> bool>(separate: F, member: &'a str) -> bool {
    separate.ensures((member,), true)
}


pub open spec fn refusal_owner_named_rule(
    owner_agent: &str, refused_agent: &str, epoch: u64, named: bool,
) -> bool {
    named == (owner_agent@ == refused_agent@ && epoch != 0)
}

#[verifier::prophetic]
pub open spec fn refusal_member_needed_rule<'a, F: FnOnce(&'a str) -> bool, G: FnOnce(&'a str) -> bool>(
    owner: Option<RefusalOwner<'a>>, refused_agent: &str, separate: F, admitted: G, needed: Option<&'a str>,
) -> bool {
    let named = owner is Some && refusal_owner_named_rule(owner->0.agent, refused_agent, owner->0.epoch, true);
    match needed {
        Some(member) => named && member == owner->0.member && separate.ensures((member,), true)
            && admitted.ensures((member,), false),
        None => !named || separate.ensures((owner->0.member,), false)
            || (separate.ensures((owner->0.member,), true) && admitted.ensures((owner->0.member,), true)),
    }
}

#[verifier::prophetic]
pub open spec fn refusal_lane_rule<'a, L, R, F: FnOnce(L, R) -> Option<&'a str>>(
    records_lanes: bool, captured: Option<R>, managed: Option<L>, version: F, target: Option<&str>,
    lane: RefusalLane<L, R>,
) -> bool {
    let active = |same: bool| exists|found: Option<&'a str>| #[trigger] version.ensures((managed->0, captured->0), found)
        && same == (found is Some && target is Some && found->0@ == target->0@);
    match lane {
        RefusalLane::Unrecorded => !records_lanes,
        RefusalLane::Hold(release, line) => records_lanes && captured == Some(release)
            && managed == Some(line) && active(true),
        RefusalLane::Stale => records_lanes && (captured is None || managed is None || active(false)),
    }
}

pub open spec fn refusal_owner_fence_rule(
    records_owners: bool, named: Option<bool>, fence: RefusalOwnerFence,
) -> bool {
    &&& (fence is Fence) == (records_owners && named == Some(true))
    &&& (fence is Unowned) == (!records_owners && named is None)
}

pub open spec fn refused_agent_unchanged_rule(
    stored_sandbox: &str, sandbox: &str, stored_revision: u64, revision: u64,
    unchanged: bool,
) -> bool {
    unchanged == (stored_sandbox@ == sandbox@ && stored_revision == revision)
}

#[verifier::prophetic]
pub open spec fn refused_checkpoint_kept_rule<T, F: FnOnce(T, T) -> bool>(
    stored: Option<T>, refused: Option<T>, same: F, kept: bool,
) -> bool {
    match (stored, refused) {
        (Some(stored), Some(refused)) => same.ensures((stored, refused), kept),
        (None, None) => kept,
        _ => !kept,
    }
}

/// The member may be a separate one.
#[verifier::prophetic]
pub open spec fn member_separate<'a, F: FnOnce(&'a str) -> bool>(separate: F, member: &'a str) -> bool {
    separate.ensures((member,), true)
}

} // verus!
