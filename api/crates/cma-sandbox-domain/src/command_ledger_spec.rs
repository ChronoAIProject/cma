verus! {

pub open spec fn exact_replay(
    requested: &ReplayIdentity,
    stored: &ReplayIdentity,
    same_owner: bool,
    same_continuation: bool,
    result: ReplayDecision,
) -> bool {
    let same_key = (stored.scope@, stored.key@) == (requested.scope@, requested.key@);
    let matches_intent = stored.fingerprint@ =~= requested.fingerprint@ && same_continuation;
    &&& (result is Corrupt) == !same_key
    &&& (result is NotFound) == (same_key && !same_owner)
    &&& (result is IdempotencyConflict) == (same_key && same_owner && !matches_intent)
    &&& (result is Existing) == (same_key && same_owner && matches_intent)
}

pub open spec fn lane_claim_effect(
    last_order: u64,
    command_order: u64,
    lease_live: bool,
    next_fence: u64,
    result: LaneClaimPlan,
) -> bool {
    let backed = command_order <= last_order;
    let in_range = next_fence + 1 <= 9223372036854775807;
    &&& (result is Busy) == (backed && lease_live)
    &&& (result is Corrupt) == (!backed || (!lease_live && !in_range))
    &&& (result is Claim) == (backed && !lease_live && in_range)
    &&& match result {
        LaneClaimPlan::Claim { fence, following_fence } => fence == next_fence && following_fence == next_fence + 1,
        _ => true,
    }
}

pub open spec fn live_claim_authority(
    expected: &ClaimIdentity,
    current: &ClaimIdentity,
    live: bool,
) -> bool {
    live && (expected.agent@, expected.command@, expected.holder@, expected.fence)
        == (current.agent@, current.command@, current.holder@, current.fence)
}

} // verus!
