use cma_operation_runner::receiver::{receiver_quiescence_frame, receiver_resource_frame, ReceiverClaim};
use cma_sandbox_domain::lease::{lease_facts, ActiveOpLease};
use cma_sandbox_ops::receiver_incarnation_rules::*;

verus! {
pub fn check_receiver_clock_source_rule<T>(cached: Option<T>) {
    let source = receiver_clock_source(cached);
    assert((source is Sample) <==> cached.is_none()); // checks receiver_clock_source_rule with receiver_incarnation::check_receiver_clock_source_rule in receiver_incarnation::receiver_clock_caches_only_a_successful_server_observation
    assert(match cached { Some(pair) => source == ReceiverClockSource::Reuse(pair), None => source is Sample });
    let original = receiver_clock_source(Some((417i64, 3u64)));
    let empty = receiver_clock_source::<(i64, u64)>(None);
    assert(original == ReceiverClockSource::Reuse((417i64, 3u64)) && empty is Sample);
}

pub fn check_receiver_watermark_plan_rule(bound: bool, observed: Option<u64>) {
    let result = receiver_watermark_plan(bound, observed);
    let embedded = receiver_watermark_plan(false, Some(17u64));
    let installed = receiver_watermark_plan(true, Some(17u64));
    let missing = receiver_watermark_plan(false, None::<u64>);
    let ghost expected = if bound { WatermarkPlan::Skip } else {
        match observed { Some(value) => WatermarkPlan::Observed(value), None => WatermarkPlan::Read }
    };
    assert(result == expected && embedded == WatermarkPlan::Observed(17u64) && installed is Skip && missing is Read); // checks receiver_watermark_plan_rule with receiver_incarnation::check_receiver_watermark_plan_rule in receiver_incarnation::receiver_watermark_plan_rule
}

pub fn check_receiver_watermark_failure_rule(failure: WatermarkFailure) {
    let result = receiver_watermark_failure(failure);
    let unavailable = receiver_watermark_failure(WatermarkFailure::Unavailable);
    let unsupported = receiver_watermark_failure(WatermarkFailure::Unsupported);
    let revoked = receiver_watermark_failure(WatermarkFailure::Revoked);
    let other = receiver_watermark_failure(WatermarkFailure::Other);
    let ghost exact = match failure {
        WatermarkFailure::Unavailable | WatermarkFailure::Unsupported => result is Continue,
        WatermarkFailure::Revoked => result is Conflict,
        WatermarkFailure::Other => result is Corrupt,
    };
    assert(exact && unavailable is Continue && unsupported is Continue && revoked is Conflict && other is Corrupt); // checks receiver_watermark_failure_rule with receiver_incarnation::check_receiver_watermark_failure_rule in receiver_incarnation::receiver_watermark_failure_rule
}

pub fn check_bound_receiver_current_rule(observed: ReceiverClaim<'_>, original: ReceiverClaim<'_>, epoch: u64) {
    let is_current = bound_receiver_current(observed, original, epoch);
    let mut same = original;
    same.epoch = 12;
    let installed = bound_receiver_current(same, original, 12);
    let old = bound_receiver_current(same, original, 11);
    let ghost original_lease = lease_facts(original.lease);
    let ghost actual_lease = lease_facts(observed.lease);
    let ghost exact = observed.epoch == epoch
        && observed.sandbox@ == original.sandbox@
        && observed.generation == original.generation
        && observed.attempt == original.attempt
        && receiver_resource_frame(observed.resource) == receiver_resource_frame(original.resource)
        && receiver_quiescence_frame(observed.target) == receiver_quiescence_frame(original.target)
        && actual_lease.0 == original_lease.0
        && actual_lease.1 == original_lease.1
        && actual_lease.2 == original_lease.2
        && actual_lease.3 == original_lease.3
        && actual_lease.4 == original_lease.4
        && actual_lease.5 >= original_lease.5
        && actual_lease.6 == original_lease.6
        && actual_lease.7 == original_lease.7;
    assert(is_current == exact && installed && !old); // checks bound_receiver_current_rule with receiver_incarnation::check_bound_receiver_current_rule in receiver_incarnation::bound_receiver_current_rule
}

pub fn check_renewed_revive_lease_rule(original: &ActiveOpLease, observed: Option<ActiveOpLease>, now: i64) {
    let ghost before = observed;
    let lease = renewed_revive_lease(original, observed, now);
    let boundary = original.observe().until_ms;
    let copied = original.copy_exact();
    let expired = renewed_revive_lease(original, Some(copied), boundary);
    let missing = renewed_revive_lease(original, None, now);
    let unchanged = original.copy_exact();
    let observed_live = renewed_revive_lease(original, Some(unchanged), now);
    let ghost retained = match &lease {
        Some(lease) => before == Some(*lease) && now < lease_facts(lease).5,
        None => true,
    };
    let ghost exact_renewal = match before {
        Some(lease) => {
            let new = lease_facts(&lease);
            let old = lease_facts(original);
            (new.0, new.1, new.2, new.3, new.4, new.6, new.7)
                == (old.0, old.1, old.2, old.3, old.4, old.6, old.7)
                && new.5 >= old.5 && now < new.5
        },
        None => false,
    };
    assert(retained && expired is None && missing is None && (lease is Some) == exact_renewal && (observed_live is Some) == (now < lease_facts(original).5)); // checks renewed_revive_lease_rule with receiver_incarnation::check_renewed_revive_lease_rule in receiver_incarnation::renewed_revive_lease_rule
}
}
