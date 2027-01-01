use cma_sandbox_domain::status::SandboxStatus;
use cma_sandbox_ops::lifecycle_parent_progress::{
    lifecycle_claim_wait, lifecycle_parent_progress, parent_claim_route, parent_final_route,
    ParentClaimObservation, ParentClaimRoute, ParentFinalObservation, ParentFinalRoute, ParentProgress,
};
use vstd::prelude::*;

verus! {

pub fn check_lifecycle_claim_wait_rule() {
    let empty = lifecycle_claim_wait(0);
    let shorter = lifecycle_claim_wait(179_999_999_999);
    let exact = lifecycle_claim_wait(180_000_000_000);
    let longer = lifecycle_claim_wait(180_000_000_001);
    let ghost bounded = empty == 0 && shorter == 179_999_999_999 && exact == 180_000_000_000
        && longer == 180_000_000_000;
    assert(bounded); // checks lifecycle_claim_wait_rule with check_lifecycle_claim_wait_rule in lifecycle_readiness::parent_wait_claim_caps_only_the_longer_budgets
}

pub fn check_lifecycle_parent_progress_rule() {
    let unseen = ParentProgress { sandbox: false, credential: false };
    let key_reported = ParentProgress { sandbox: false, credential: true };
    let runtime = lifecycle_parent_progress(unseen, SandboxStatus::Provisioning, true, false);
    let key = lifecycle_parent_progress(unseen, SandboxStatus::Provisioning, false, true);
    let active = lifecycle_parent_progress(key_reported, SandboxStatus::Active, false, false);
    let absent = lifecycle_parent_progress(unseen, SandboxStatus::Provisioning, false, false);
    let ghost exact = runtime.sandbox && !runtime.credential && !key.sandbox && key.credential
        && active.sandbox && !active.credential && !absent.sandbox && !absent.credential;
    assert(exact); // checks lifecycle_parent_progress_rule with check_lifecycle_parent_progress_rule in lifecycle_readiness::parent_progress_qualifies_each_original_observation
}


pub fn check_parent_claim_route_rule() {
    let ready = parent_claim_route::<u64, u64>(ParentClaimObservation::Ready(7), true);
    let refused = parent_claim_route::<u64, _>(ParentClaimObservation::Refused(11u64), true);
    let retry = parent_claim_route::<u64, _>(
        ParentClaimObservation::TemporarilyUnavailable(13u64), true,
    );
    let early = parent_claim_route::<u64, _>(
        ParentClaimObservation::TemporarilyUnavailable(13u64), false,
    );
    let timed = parent_claim_route::<u64, u64>(ParentClaimObservation::TimedOut, false);
    let exhausted = parent_claim_route::<u64, u64>(ParentClaimObservation::TimedOut, true);
    let ghost exact = ready == ParentClaimRoute::Ready(7u64)
        && refused == ParentClaimRoute::Propagate(11u64)
        && retry is RetryAfterClaim && early == ParentClaimRoute::Propagate(13u64)
        && timed is Unavailable && exhausted is RetryAfterClaim;
    assert(exact); // checks parent_claim_route_rule with check_parent_claim_route_rule in lifecycle_readiness::parent_wait_routes_the_actual_claim_and_final_reads
}

pub fn check_parent_final_route_rule() {
    let ready = parent_final_route::<u64, u64>(ParentFinalObservation::Ready(7));
    let refused = parent_final_route::<u64, _>(ParentFinalObservation::Refused(11u64));
    let late = parent_final_route::<u64, u64>(ParentFinalObservation::TemporarilyUnavailable);
    let pending = parent_final_route::<u64, u64>(ParentFinalObservation::Pending);
    let timeout = parent_final_route::<u64, u64>(ParentFinalObservation::TimedOut);
    let ghost exact = ready == ParentFinalRoute::Ready(7u64)
        && refused == ParentFinalRoute::Propagate(11u64)
        && late is ReadinessTimeout && pending is ReadinessTimeout && timeout is ReadinessTimeout;
    assert(exact); // checks parent_final_route_rule with check_parent_final_route_rule in lifecycle_readiness::parent_wait_routes_the_actual_claim_and_final_reads
}

}
