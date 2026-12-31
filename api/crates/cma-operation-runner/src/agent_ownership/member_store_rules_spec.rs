verus! {

pub open spec fn member_change_result(draining: bool, change: MemberChange) -> bool {
    change is Withdraw <==> draining
}

pub open spec fn heartbeat_budget_result(remaining_ms: u128, budget: Option<i64>) -> bool {
    &&& (budget is Some <==> 250 < remaining_ms && remaining_ms - 250 <= i64::MAX)
    &&& (budget matches Some(budget) ==> budget == remaining_ms - 250)
}

pub open spec fn heartbeat_read_result(remaining_ns: u128, budget: Option<u64>) -> bool {
    let longest = HEARTBEAT_INTERVAL_MS as int * 1_000_000;
    &&& (budget is Some <==> remaining_ns >= 1_000_000)
    &&& (budget matches Some(budget) ==> budget == if remaining_ns < longest { remaining_ns as int } else { longest })
}

pub open spec fn readback_expiry_result(
    concern_code: Option<i32>, labelled: bool, ordered_at: Option<u32>, member: Option<&str>,
    instance: &str, expires_at_ms: Option<i64>, expiry: Option<i64>,
) -> bool {
    let unconfirmed = concern_code == Some(50i32) && !labelled && ordered_at is Some
        && (member matches Some(member) && member@ == instance@);
    expiry == if unconfirmed { expires_at_ms } else { None }
}

pub open spec fn renewal_proof_result(
    member: Option<(bool, i64)>, now_ms: i64, written_ms: i64, read_ms: u128, proof: RenewalProof,
) -> bool {
    &&& (proof is Gone <==> !(member matches Some((draining, expires)) && !draining && expires > now_ms))
    &&& (proof is Confirmed <==> member == Some((false, written_ms)) && written_ms > now_ms && written_ms - now_ms > read_ms)
}

pub open spec fn heartbeat_match_result(
    value: HeartbeatValue<'_>, instance: &str, found: HeartbeatMatch,
) -> bool {
    &&& (found is Miss <==> value is Null)
    &&& (found is Applied <==> (value matches HeartbeatValue::Member(member) && member@ == instance@))
}

pub open spec fn heartbeat_ended_result(command_code: Option<i32>, ended: bool) -> bool {
    ended <==> command_code == Some(50i32)
}

pub open spec fn member_serves_result(
    draining: bool, expires_at_ms: i64, now_ms: i64, serves: bool,
) -> bool {
    serves <==> !draining && expires_at_ms > now_ms
}

pub open spec fn unreadable_member_result(
    contained: bool, protocol: Option<i64>, treated: UnreadableMember,
) -> bool {
    let foreign = protocol matches Some(version) && version != PROTOCOL_VERSION;
    &&& (treated is Refuse <==> !contained)
    &&& (treated is Incompatible <==> contained && foreign)
}

pub open spec fn member_expiry_result(
    requested: &str, stored: &str, protocol: u32, expires_at_ms: i64, now_ms: i64,
    expiry: MemberExpiry,
) -> bool {
    let same = stored@ == requested@;
    let current = protocol == PROTOCOL_VERSION;
    &&& (expiry is WrongMember <==> !same)
    &&& (expiry is Incompatible <==> same && !current)
    &&& (expiry is Expired <==> same && current && expires_at_ms <= now_ms)
}

pub open spec fn live_remaining_result(remaining_ms: i64, left: Option<u64>) -> bool {
    &&& (left is Some <==> remaining_ms > 0)
    &&& (left matches Some(left) ==> left == remaining_ms)
}

pub open spec fn owned_lease_result(member_ms: u64, owner_ms: u64, left: u64) -> bool {
    &&& left <= member_ms
    &&& left <= owner_ms
    &&& (left == member_ms || left == owner_ms)
}

pub open spec fn write_first_result(write_ns: i128, call_ns: i128, first: bool) -> bool {
    first <==> write_ns <= call_ns
}

}
