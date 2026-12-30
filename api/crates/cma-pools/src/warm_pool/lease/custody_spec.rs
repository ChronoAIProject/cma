use crate::{lease_custody, lease_identity};

verus! {

pub open spec fn custody_refusal_label(refusal: Refusal, tag: &str) -> bool {
    &&& (refusal is ReadFailed) == (tag@ == "read_failed"@)
    &&& (refusal is TargetAbsent) == (tag@ == "target_absent"@)
    &&& (refusal is Retired) == (tag@ == "retired"@)
    &&& (refusal is RetirementStarted) == (tag@ == "retirement_started"@)
    &&& (refusal is FenceSuperseded) == (tag@ == "fence_superseded"@)
    &&& (refusal is LeaseReleased) == (tag@ == "lease_released"@)
    &&& (refusal is LeaseLapsing) == (tag@ == "lease_lapsing"@)
    &&& (refusal is MutationPending) == (tag@ == "mutation_pending"@)
    &&& (refusal is AdmissionRefused) == (tag@ == "admission_refused"@)
}

pub open spec fn custody_fence(last_fence: u64, held: Option<&PoolOpLease>, result: u64) -> bool {
    &&& result >= last_fence
    &&& match held {
        None => result == last_fence,
        Some(lease) => result >= lease_identity(lease).2
            && (result == last_fence || result == lease_identity(lease).2),
    }
}

pub open spec fn custody_remaining(until: i64, now: i64, result: i64) -> bool {
    let delta = until as int - now as int;
    if delta < i64::MIN as int { result == i64::MIN }
    else if delta > i64::MAX as int { result == i64::MAX }
    else { result as int == delta }
}

pub open spec fn custody_margin(remaining: i64, result: bool) -> bool {
    result == (remaining >= 2500)
}

pub open spec fn provider_write_custody(
    record: Option<(&WarmPoolTarget, u64)>,
    lease: &PoolOpLease,
    now: i64,
    result: Result<(), Refusal>,
) -> bool {
    match record {
        None => result == Err(Refusal::TargetAbsent),
        Some((target, last_fence)) => {
            let available = !(target.status is Removing || target.status is Retired);
            let superseded = last_fence > lease_identity(lease).2 || (target.op_lease matches Some(held)
                && lease_identity(&held).2 > lease_identity(lease).2);
            let matching = |held: PoolOpLease| lease_identity(&held).0 == lease_identity(lease).0 && lease_identity(&held).2 == lease_identity(lease).2;
            let owns = target.op_lease matches Some(held) && matching(held);
            let covers = target.op_lease matches Some(held)
                && lease_custody(&held).1 as int - now as int >= 2500;
            &&& (result == Err(Refusal::Retired)) == (target.status is Retired)
            &&& (result == Err(Refusal::RetirementStarted)) == (target.status is Removing)
            &&& (result == Err(Refusal::FenceSuperseded)) == (available && superseded)
            &&& (result == Err(Refusal::LeaseReleased)) == (available && !superseded && !owns)
            &&& (result == Err(Refusal::LeaseLapsing)) == (available && !superseded && owns && !covers)
            &&& (result == Ok(())) == (available && !superseded && owns && covers)
        },
    }
}

}
