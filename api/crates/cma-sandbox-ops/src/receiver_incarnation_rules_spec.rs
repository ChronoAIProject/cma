use cma_operation_runner::receiver::{receiver_quiescence_frame, receiver_resource_frame};
use cma_sandbox_domain::lease::lease_facts;

verus! {
pub open spec fn receiver_clock_source_rule<T>(
    cached: Option<T>, source: ReceiverClockSource<T>,
) -> bool {
    match source {
        ReceiverClockSource::Reuse(pair) => cached == Some(pair),
        ReceiverClockSource::Sample => cached is None,
    }
}

pub open spec fn receiver_watermark_plan_rule<T>(bound: bool, observed: Option<T>, plan: WatermarkPlan<T>) -> bool {
    match plan {
        WatermarkPlan::Skip => bound,
        WatermarkPlan::Observed(watermark) => !bound && observed == Some(watermark),
        WatermarkPlan::Read => !bound && observed is None,
    }
}

pub open spec fn unchanged_lease_identity(current: &ActiveOpLease, original: &ActiveOpLease) -> bool {
    let new = lease_facts(current);
    let old = lease_facts(original);
    (new.0, new.1, new.2, new.3, new.4, new.6, new.7)
        == (old.0, old.1, old.2, old.3, old.4, old.6, old.7)
}

pub open spec fn bound_receiver_current_rule(
    observed: ReceiverClaim<'_>, original: ReceiverClaim<'_>, installed_epoch: u64, current: bool,
) -> bool {
    current <==> observed.epoch == installed_epoch
        && (observed.sandbox@, observed.attempt, observed.generation,
            receiver_resource_frame(observed.resource), receiver_quiescence_frame(observed.target))
            == (original.sandbox@, original.attempt, original.generation,
                receiver_resource_frame(original.resource), receiver_quiescence_frame(original.target))
        && unchanged_lease_identity(observed.lease, original.lease)
        && lease_facts(observed.lease).5 >= lease_facts(original.lease).5
}

pub open spec fn live_renewal(lease: &ActiveOpLease, original: &ActiveOpLease, now: i64) -> bool {
    unchanged_lease_identity(lease, original)
        && lease_facts(lease).5 >= lease_facts(original).5
        && now < lease_facts(lease).5
}

pub open spec fn renewed_revive_lease_rule(
    original: &ActiveOpLease, observed: Option<ActiveOpLease>, now: i64, lease: Option<ActiveOpLease>,
) -> bool {
    match lease {
        Some(lease) => observed == Some(lease) && live_renewal(&lease, original, now),
        None => !(observed matches Some(lease) && live_renewal(&lease, original, now)),
    }
}

pub open spec fn receiver_watermark_failure_rule(failure: WatermarkFailure, result: WatermarkDisposition) -> bool {
    &&& (result is Continue) <==> (failure is Unavailable || failure is Unsupported)
    &&& (result is Conflict) <==> failure is Revoked
    &&& (result is Corrupt) <==> failure is Other
}
}
