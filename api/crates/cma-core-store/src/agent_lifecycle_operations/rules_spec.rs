verus! {

pub open spec fn lifecycle_takeover_claim_rule(fence: i64, token: &str, expected: &str, names: bool) -> bool {
    names == (fence > 0 && token@ == expected@)
}

pub open spec fn lifecycle_held_rule(
    named: Option<(&str, i64)>, same_token: bool, stored: Option<(&str, i64)>, held: bool,
) -> bool {
    held <==> {
        &&& same_token
        &&& named is Some
        &&& stored is Some
        &&& stored->Some_0.0@ == named->Some_0.0@
        &&& stored->Some_0.1 == named->Some_0.1
    }
}

pub open spec fn lifecycle_sealed_rule(matched: u64, sealed: bool) -> bool {
    sealed == (matched == 1)
}

pub open spec fn lifecycle_scope_rule(connection_wait: bool, scope: ClaimScope) -> bool {
    (scope is Connection) == connection_wait
}

pub open spec fn lifecycle_holders_rule(holders: usize, left: bool) -> bool {
    left == (holders > 0)
}

pub open spec fn lifecycle_takeover_rule(holder: &str, successor: &str, fence: i64, allowed: bool) -> bool {
    allowed == (holder@ != successor@ && fence < i64::MAX)
}

pub open spec fn lifecycle_outcome_rule(claimed: bool, outcome: &'static str) -> bool {
    outcome@ == if claimed { "applied"@ } else { "superseded"@ }
}

pub open spec fn lifecycle_member_rule(bytes: usize, named: bool) -> bool {
    named == (bytes > 0)
}

pub open spec fn lifecycle_fence_rule(fence: Option<i64>, source: FenceSource) -> bool {
    source == match fence {
        Some(fence) => FenceSource::Exact(fence),
        None => FenceSource::Imported,
    }
}

pub open spec fn lifecycle_version_rule(version: i64, current: bool) -> bool {
    current == (version == 1)
}

pub open spec fn lifecycle_request_rule(saved: &str, requested: &str, same: bool) -> bool {
    same == (saved@ == requested@)
}

pub open spec fn lifecycle_winner_rule<R>(found: Option<R>, answer: Result<R, NotVisible>) -> bool {
    match found {
        Some(winner) => answer == Ok::<R, NotVisible>(winner),
        None => answer is Err,
    }
}

} // verus!
