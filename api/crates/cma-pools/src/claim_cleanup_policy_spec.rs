verus! {

pub open spec fn claim_detach_pool_rule(
    kind: PoolClaimDetachKind, expected: &str, stored: &str, result: Result<(), CleanupLeasePoolError>,
) -> bool {
    let valid = kind is Adoption || cleanup_pool_id_rule(stored, true);
    let same = expected@ == stored@;
    &&& (result is Ok) <==> (valid && same)
    &&& (result matches Err(CleanupLeasePoolError::Malformed)) <==> !valid
    &&& (result matches Err(CleanupLeasePoolError::DifferentPool)) <==> (valid && !same)
}

pub open spec fn pool_write_matched_rule(matched: u64, result: bool) -> bool {
    result <==> matched == 1
}

pub open spec fn pool_claim_cleanup_step_rule(
    finality: bool,
    finish: PoolClaimFinish,
    result: PoolClaimCleanupStep,
) -> bool {
    let settled = finish matches PoolClaimFinish::Applied(status) && status is Settled;
    let expected = if !finality {
        PoolClaimCleanupStep::Defer
    } else if finish is NotAttempted {
        PoolClaimCleanupStep::Finish
    } else if settled {
        PoolClaimCleanupStep::DeleteLease
    } else {
        PoolClaimCleanupStep::Stop
    };
    result == expected
}

pub open spec fn pool_claim_detach_write_rule(
    kind: PoolClaimDetachKind, pool_id: &str, now: i64, result: Option<PoolClaimDetachWrite<'_>>,
) -> bool {
    &&& (result is Some) <==> (kind is Adoption || cleanup_pool_id_rule(pool_id, true))
    &&& (result matches Some(write) ==> {
        &&& write.pool_id@ == pool_id@
        &&& write.min_active_claims == 1 && write.active_claims_delta == -1
        &&& write.detached_at_ms == now
        &&& write.updated_at_ms == if kind is Adoption { Some(now) } else { None }
    })
}

pub open spec fn cleanup_control_character(scalar: char) -> bool {
    (scalar as u32) < 32 || 127 <= (scalar as u32) < 160
}

pub open spec fn cleanup_pool_id_rule(value: &str, result: bool) -> bool {
    result <==> {
        &&& exists |i: int| 0 <= i < value@.len() && !(#[trigger] value@[i]).is_whitespace()
        &&& forall |i: int| 0 <= i < value@.len() ==> !cleanup_control_character(#[trigger] value@[i])
    }
}

}
