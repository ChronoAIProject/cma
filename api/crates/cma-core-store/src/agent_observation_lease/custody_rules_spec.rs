verus! {

pub open spec fn observation_member(member: &Member, instance: &str, now_ms: i64) -> bool {
    &&& member.instance_id@ == instance@
    &&& now_ms < member.expires_at_ms
    &&& !member.draining
}

pub open spec fn observation_member_rule(member: &Member, instance: &str, now_ms: i64, result: bool) -> bool {
    result <==> observation_member(member, instance, now_ms)
}

pub open spec fn serving_member_rule(membership: &Membership, instance: &str, result: Option<usize>) -> bool {
    let serves = |i: int| observation_member(&membership.members@[i], instance, membership.now_ms);
    match result {
        Some(index) => index < membership.members@.len() && serves(index as int)
            && forall |i: int| 0 <= i < index ==> !observation_member(#[trigger] &membership.members@[i], instance, membership.now_ms),
        None => forall |i: int| 0 <= i < membership.members@.len()
            ==> !observation_member(#[trigger] &membership.members@[i], instance, membership.now_ms),
    }
}

pub open spec fn lease_renewal_rule(lease: &LeaseFacts, membership: &Membership, result: bool) -> bool {
    result <==> {
        &&& lease.expires - membership.now_ms < 5000
        &&& exists |i: int| 0 <= i < membership.members@.len()
            && observation_member(#[trigger] &membership.members@[i], lease.instance_id, membership.now_ms)
    }
}

pub open spec fn lease_time_left(lease_ends: i64, member_ends: i64, now_ms: i64) -> int {
    let ends = if lease_ends < member_ends { lease_ends } else { member_ends };
    if ends - now_ms > i64::MAX { i64::MAX as int } else { ends - now_ms }
}

pub open spec fn lease_destination_rule(
    lease: &LeaseFacts, created_at: &str, membership: &Membership, result: Result<Serving, LeaseRefusal>,
) -> bool {
    if lease.created_at@ != created_at@ {
        result == Err::<Serving, LeaseRefusal>(LeaseRefusal::Incarnation)
    } else if serving_member_rule(membership, lease.instance_id, None) {
        result == Err::<Serving, LeaseRefusal>(LeaseRefusal::Member)
    } else if lease.expires <= membership.now_ms {
        result == Err::<Serving, LeaseRefusal>(LeaseRefusal::Expired)
    } else {
        &&& result matches Ok(serving)
        &&& serving_member_rule(membership, lease.instance_id, Some(serving.member))
        &&& serving.remaining_ms == lease_time_left(
            lease.expires, membership.members@[serving.member as int].expires_at_ms, membership.now_ms)
    }
}

pub open spec fn moved_observer_rule(holder: &str, own: &str, moved: bool, result: bool) -> bool {
    result <==> holder@ == own@ && moved
}

pub open spec fn observation_extension_rule(expires: i64, now: i64, duration: i64, live: bool) -> bool {
    live <==> expires as int - now as int >= duration as int
}

}
