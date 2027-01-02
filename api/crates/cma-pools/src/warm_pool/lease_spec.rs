
verus! {
pub open spec fn same_lease(a: &PoolOpLease, b: &PoolOpLease) -> bool {
    &&& lease_identity(a) == lease_identity(b)
    &&& lease_custody(a) == lease_custody(b)
}
pub closed spec fn lease_identity(a: &PoolOpLease) -> (Seq<char>, PoolOpKind, u64, Option<u64>) {
    (a.op_id@, a.op_kind, a.op_fence, a.admitted_fence)
}
pub closed spec fn lease_custody(a: &PoolOpLease) -> (Seq<char>, i64, i64, OpExecPhase) {
    (a.owner_member@, a.lease_until_ms, a.deadline_at_ms, a.phase)
}

pub open spec fn optional_lease_copy(before: Option<PoolOpLease>, after: Option<PoolOpLease>) -> bool {
    match (before, after) {
        (None, None) => true,
        (Some(before), Some(after)) => same_lease(&before, &after),
        _ => false,
    }
}
}

verus! {
pub open spec fn budget(kind: PoolOpKind) -> int {
    match kind {
        PoolOpKind::PrepareCandidate => 900000,
        PoolOpKind::PromoteCandidate => 30000,
        PoolOpKind::EnsureColdPool | PoolOpKind::ResizePool => 60000,
        PoolOpKind::DrainPool | PoolOpKind::RetirePool => 180000,
    }
}
pub open spec fn deadline_budget(kind: PoolOpKind, r: i64) -> bool { r == budget(kind) }
pub open spec fn lease_expiration(now: i64, r: Option<i64>) -> bool {
    r == if now + 5000 <= i64::MAX { Some((now + 5000) as i64) } else { None }
}
pub open spec fn original_fence(lease: &PoolOpLease) -> u64 {
    lease_identity(lease).3.unwrap_or(lease_identity(lease).2)
}
pub open spec fn source_fence(lease: &PoolOpLease, r: u64) -> bool { r == original_fence(lease) }

pub open spec fn effect_input(lease: &PoolOpLease, resource_id: String, output: (String, &str, u64)) -> bool {
    (output.0@, output.1@, output.2) == (resource_id@, lease_identity(lease).0, original_fence(lease))
}

/// A free target: the same operation goes on, or a new one follows. No lease only where the lease rule gives none.
pub open spec fn free_target_step(
    incumbent: Option<&PoolOpLease>, operation: String, kind: PoolOpKind, owner: String, now: i64,
    answer: TargetLeaseStep<'_>,
) -> bool {
    let lease = incumbent->0;
    if incumbent is None || lease_identity(lease).0 != operation@ {
        match answer {
            TargetLeaseStep::Install(next) => lease_successor(incumbent, operation, kind, owner, now, Some(next)),
            TargetLeaseStep::Impossible(fault) => fault is Successor && lease_successor(incumbent, operation, kind, owner, now, None),
            _ => false,
        }
    } else if lease_custody(lease).0 == owner@ {
        match answer {
            TargetLeaseStep::Install(next) => lease_reacquire(lease, now, Some(next)),
            TargetLeaseStep::Impossible(fault) => fault is Reacquire && lease_reacquire(lease, now, None),
            _ => false,
        }
    } else {
        match answer {
            TargetLeaseStep::Install(next) => lease_takeover(lease, owner, now, Some(next)),
            TargetLeaseStep::Impossible(fault) => fault is TakeOver && lease_takeover(lease, owner, now, None),
            _ => false,
        }
    }
}

pub open spec fn target_lease_step_rule(
    status: WarmPoolStatus, incumbent: Option<&PoolOpLease>, operation: String, kind: PoolOpKind,
    owner: String, now: i64, answer: TargetLeaseStep<'_>,
) -> bool {
    if status is Retired {
        answer is Ended
    } else if incumbent is Some && now < lease_custody(incumbent->0).1 {
        if lease_custody(incumbent->0).0 != owner@ {
            answer is Held
        } else {
            match answer {
                TargetLeaseStep::Renew(next) => lease_renewal(incumbent->0, now, Some(next)),
                TargetLeaseStep::Keep(same) => same == incumbent->0 && lease_renewal(incumbent->0, now, None),
                _ => false,
            }
        }
    } else {
        free_target_step(incumbent, operation, kind, owner, now, answer)
    }
}

pub open spec fn lease_fault_rule(fault: LeaseFault, text: &str) -> bool {
    text@ == match fault {
        LeaseFault::Successor => "pool_op_successor"@,
        LeaseFault::Reacquire => "pool_op_reacquire"@,
        LeaseFault::TakeOver => "pool_op_takeover"@,
    }
}

pub open spec fn promotion_lease_action(lease: Option<&PoolOpLease>, fence: Option<u64>, owner: &str,
    r: Result<PromotionLeaseAction, PromotionLeaseRefusal>) -> bool {
    &&& (r matches Err(PromotionLeaseRefusal::Superseded)) == (lease.is_none() && fence.is_some())
    &&& (r matches Ok(PromotionLeaseAction::Start)) == (lease.is_none() && fence.is_none())
    &&& if let Some(current) = lease {
        let agrees = fence == Some(lease_identity(current).2);
        &&& (r matches Err(PromotionLeaseRefusal::StaleFence)) == !agrees
        &&& if agrees {
            r == Ok(if owner@ == lease_custody(current).0 {
                PromotionLeaseAction::Keep(current)
            } else {
                PromotionLeaseAction::TakeOver(current)
            })
        } else { true }
    } else { true }
}

pub open spec fn lease_successor(previous: Option<&PoolOpLease>, id: String, kind: PoolOpKind,
    owner: String, now: i64, r: Option<PoolOpLease>) -> bool {
    let last = if previous.is_some() { lease_identity(previous->Some_0).2 } else { 0u64 };
    let refused = id@.len() == 0 || owner@.len() == 0
        || (previous.is_some() && lease_identity(previous->Some_0).0 == id@)
        || last >= 9223372036854775807 || now + budget(kind) > i64::MAX;
    match r {
        None => refused,
        Some(next) => !refused && lease_identity(&next) == (id@, kind, (last+1) as u64, None)
            && lease_custody(&next) == (owner@, (now+5000) as i64, (now+budget(kind)) as i64, OpExecPhase::Executing),
    }
}

pub open spec fn lease_renewal(old: &PoolOpLease, now: i64, r: Option<PoolOpLease>) -> bool {
    let (owner, until, deadline, phase) = lease_custody(old);
    let allowed = now < until && until <= now + 5000 <= i64::MAX;
    match r {
        None => !allowed,
        Some(next) => allowed && lease_identity(&next) == lease_identity(old)
            && lease_custody(&next) == (owner, (now+5000) as i64, deadline, phase),
    }
}

pub open spec fn custody_change(old: &PoolOpLease, owner: String, now: i64, r: Option<PoolOpLease>) -> bool {
    custody_result(old, owner@, now, r)
}

pub open spec fn custody_result(old: &PoolOpLease, owner: Seq<char>, now: i64, r: Option<PoolOpLease>) -> bool {
    let (id, kind, fence, _) = lease_identity(old);
    let (_, _, deadline, phase) = lease_custody(old);
    let allowed = fence < 9223372036854775807 && now + 5000 <= i64::MAX;
    match r {
        None => !allowed,
        Some(next) => allowed
            && lease_identity(&next) == (id, kind, (fence+1) as u64, Some(original_fence(old)))
            && lease_custody(&next) == (owner, (now+5000) as i64, deadline, phase),
    }
}

pub open spec fn lease_takeover(old: &PoolOpLease, owner: String, now: i64, r: Option<PoolOpLease>) -> bool {
    if owner@.len() == 0 || owner@ == lease_custody(old).0 { r.is_none() }
    else { custody_result(old, owner@, now, r) }
}

pub open spec fn lease_reacquire(old: &PoolOpLease, now: i64, r: Option<PoolOpLease>) -> bool {
    let (owner, until, _, _) = lease_custody(old);
    if now < until || owner.len() == 0 { r.is_none() }
    else { custody_result(old, owner, now, r) }
}

pub open spec fn lease_promotion(old: &PoolOpLease, owner: String, now: i64, r: Option<PoolOpLease>) -> bool {
    let (id, _, fence, _) = lease_identity(old);
    let allowed = owner@.len() > 0 && fence < 9223372036854775807 && now + 30000 <= i64::MAX;
    match r {
        None => !allowed,
        Some(next) => allowed
            && lease_identity(&next) == (id, PoolOpKind::PromoteCandidate, (fence+1) as u64, Some(original_fence(old)))
            && lease_custody(&next) == (owner@, (now+5000) as i64, (now+30000) as i64, OpExecPhase::Executing),
    }
}

pub open spec fn claim_lease_validation(l: &PoolClaimLease, r: Result<(), WarmPoolModelError>) -> bool {
    let bytes = vstd::utf8::encode_utf8(l.claim_key@);
    r == if bytes.len() != 64 || !(forall |i: int| 0 <= i < 64 ==> crate::runtime_pointer::hex_digit(#[trigger] bytes[i])) {
        Err(WarmPoolModelError::InvalidSha256("claim_key"))
    } else if l.pool_id@.len() == 0 { Err(WarmPoolModelError::EmptyField("pool_id")) }
    else if l.sandbox_id@.len() == 0 { Err(WarmPoolModelError::EmptyField("sandbox_id")) }
    else if l.owner_id@.len() == 0 { Err(WarmPoolModelError::EmptyField("owner_id")) }
    else if l.claim_name@.len() == 0 { Err(WarmPoolModelError::EmptyField("claim_name")) }
    else if l.op_id@.len() == 0 { Err(WarmPoolModelError::EmptyField("op_id")) }
    else if l.op_fence == 0 { Err(WarmPoolModelError::ZeroFence) }
    else if l.op_fence > 9223372036854775807 { Err(WarmPoolModelError::SignedRangeOverflow("op_fence")) }
    else { Ok(()) }
}
}
