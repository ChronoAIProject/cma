use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn status_tag(s: WarmPoolStatus, r: &str) -> bool {
    &&& (s is Preparing) == (r@ == "preparing"@)
    &&& (s is Active) == (r@ == "active"@)
    &&& (s is Draining) == (r@ == "draining"@)
    &&& (s is Removing) == (r@ == "removing"@)
    &&& (s is Retired) == (r@ == "retired"@)
}
pub open spec fn mode_tag(s: WarmPoolMode, r: &str) -> bool {
    &&& (s is LaneDefault) == (r@ == "lane_default"@)
    &&& (s is OperatorCustom) == (r@ == "operator_custom"@)
    &&& (s is OnDemandCold) == (r@ == "on_demand_cold"@)
}
pub open spec fn lane_tag(s: WarmPoolLane, r: &str) -> bool {
    &&& (s is Agent) == (r@ == "agent"@)
    &&& (s is Machine) == (r@ == "machine"@)
}
pub open spec fn status_terminal(s: WarmPoolStatus,r: bool) -> bool { r == (s is Retired) }
pub open spec fn status_accepts_claims(s: WarmPoolStatus,r: bool) -> bool { r == (s is Active) }
pub open spec fn status_requires_empty(s: WarmPoolStatus,r: bool) -> bool { r == (s is Removing || s is Retired) }
pub open spec fn machine_lane(s: WarmPoolLane,r: bool) -> bool { r == (s is Machine) }
pub open spec fn lane_from_flag(machine: bool, r: WarmPoolLane) -> bool { (r is Machine) == machine }
pub open spec fn target_lane(pool: &WarmPoolTarget, r: WarmPoolLane) -> bool { (r is Machine) == pool.lane_machine }
pub open spec fn ready_to_remove(pool: &WarmPoolTarget, r: bool) -> bool {
    r == (pool.status is Draining && pool.active_claims == 0)
}
pub open spec fn cooldown_elapsed(pool: &WarmPoolTarget, now: i64, r: bool) -> bool {
    r == (pool.retire_eligible_after_ms.is_some() && now >= pool.retire_eligible_after_ms->Some_0)
}
pub open spec fn idle_deadline(pool: &WarmPoolTarget) -> Option<i64> {
    let ttl = match pool.idle_ttl_ms {
        Some(n) if n >= 0 => n as int,
        _ => 300000int,
    };
    let end = pool.last_detached_at_ms + ttl;
    if pool.mode is OnDemandCold && pool.status is Active && pool.active_claims == 0 {
        Some(if end > i64::MAX { i64::MAX } else { end as i64 })
    } else { None }
}
pub open spec fn cold_deadline(pool: &WarmPoolTarget, r: Option<i64>) -> bool { r == idle_deadline(pool) }
pub open spec fn cold_expiry(pool: &WarmPoolTarget, now: i64, r: bool) -> bool {
    r == (idle_deadline(pool).is_some() && now >= idle_deadline(pool)->Some_0)
}
pub open spec fn nonempty_value(value: &str, field: &'static str, r: Result<(), WarmPoolModelError>) -> bool {
    r == if value@.len() > 0 { Ok(()) } else { Err(WarmPoolModelError::EmptyField(field)) }
}
pub open spec fn sha256_text(value: &str, field: &'static str, r: Result<(), WarmPoolModelError>) -> bool {
    let bytes = value.spec_bytes();
    r == if bytes.len() == 64 && (forall |i: int| 0 <= i < 64 ==> crate::runtime_pointer::hex_digit(#[trigger] bytes[i])) {
        Ok(())
    } else { Err(WarmPoolModelError::InvalidSha256(field)) }
}
pub open spec fn signed_value(value: u64, field: &'static str, r: Result<(), WarmPoolModelError>) -> bool {
    r == if value <= 9223372036854775807 { Ok(()) } else { Err(WarmPoolModelError::SignedRangeOverflow(field)) }
}
pub open spec fn signed_successor(previous: u64, r: Option<u64>) -> bool {
    if previous < 9223372036854775807 { r == Some((previous + 1) as u64) } else { r.is_none() }
}


pub open spec fn lane_shard(lane: WarmPoolLane, r: u16) -> bool {
    r == if lane is Machine { 900u16 } else { 157u16 }
}

pub open spec fn target_validation(p: &WarmPoolTarget, expected: u16, r: Result<(), WarmPoolModelError>) -> bool {
    let bytes = vstd::utf8::encode_utf8(p.isolation_profile_sha256@);
    r == if p.pool_id@.len() == 0 { Err(WarmPoolModelError::EmptyField("pool_id")) }
    else if p.shard_id >= 1024 || p.shard_id != expected {
        Err(WarmPoolModelError::ShardMismatch { expected, actual: p.shard_id })
    } else if bytes.len() != 64 || !(forall |i: int| 0 <= i < 64 ==> crate::runtime_pointer::hex_digit(#[trigger] bytes[i])) {
        Err(WarmPoolModelError::InvalidSha256("isolation_profile_sha256"))
    } else if p.target_replicas > 1000 {
        Err(WarmPoolModelError::ReplicasOutOfRange { value: p.target_replicas })
    } else if p.mode is OnDemandCold && p.target_replicas != 0 {
        Err(WarmPoolModelError::ColdPoolNonZeroReplicas { value: p.target_replicas })
    } else if p.operator_replicas.is_some() && p.operator_replicas->Some_0 > 1000 {
        Err(WarmPoolModelError::ReplicasOutOfRange { value: p.operator_replicas->Some_0 })
    } else if p.active_claims > 9223372036854775807 { Err(WarmPoolModelError::SignedRangeOverflow("active_claims")) }
    else if p.release_seq > 9223372036854775807 { Err(WarmPoolModelError::SignedRangeOverflow("release_seq")) }
    else if (p.status is Removing || p.status is Retired) && p.active_claims > 0 {
        Err(WarmPoolModelError::NonZeroActiveClaimsInRemoval { status: p.status, active_claims: p.active_claims })
    } else if p.idle_ttl_ms.is_some() && p.idle_ttl_ms->Some_0 < 0 {
        Err(WarmPoolModelError::NegativeDuration("idle_ttl_ms"))
    } else { Ok(()) }
}

}
