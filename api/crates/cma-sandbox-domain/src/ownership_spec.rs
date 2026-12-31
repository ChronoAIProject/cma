verus! {

pub open spec fn member_live_result(member: &Member, sampled_at: i64, live: bool) -> bool {
    live == (sampled_at < member.expires_at_ms)
}

pub open spec fn member_claim_result(member: &Member, sampled_at: i64, allowed: bool) -> bool {
    allowed == (sampled_at < member.expires_at_ms && PROTOCOL_VERSION == member.protocol
        && member.owned_agents < member.max_owned_agents && !member.draining)
}

pub open spec fn compatible_member(member: Member, sampled_at: i64) -> bool {
    sampled_at < member.expires_at_ms ==> member.protocol == PROTOCOL_VERSION
}

pub open spec fn compatible_membership_result(sample: &Membership, result: Result<(), OwnershipError>) -> bool {
    if forall|i: int| 0 <= i < sample.members@.len()
        ==> compatible_member(#[trigger] sample.members@[i], sample.now_ms) {
        result is Ok
    } else {
        result is Err && result->Err_0 is IncompatibleProtocol
    }
}

}
