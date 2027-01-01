use cma_sandbox_adapter::claim_readiness_policy::*;
use vstd::prelude::*;

verus! {

pub fn create_readiness_uses_the_guard_switch_and_reflector() {
    let ordinary_get = create_readiness_route(false, false);
    let ordinary_watch = create_readiness_route(false, true);
    let guarded_watch = create_readiness_route(true, true);
    let guarded_get = create_readiness_route(true, false);
    assert(ordinary_get is Ordinary && ordinary_watch is Ordinary && guarded_watch is GuardedWatch && guarded_get is GuardedGet); // checks create_readiness_route_rule with claim_readiness::create_readiness_uses_the_guard_switch_and_reflector in claim_readiness::native_create_readiness_uses_the_guard_switch_and_reflector
}

pub fn scheduler_ignores_stale_pod_conditions() {
    proof { reveal_strlit("Pending"); reveal_strlit("Running"); reveal_strlit("host"); }
    let pending = claim_readiness_pending_schedule(false, true, None, Some("Pending"));
    let scheduled = claim_readiness_pending_schedule(false, true, Some("host"), Some("Pending"));
    let deleting = claim_readiness_pending_schedule(true, true, None, Some("Pending"));
    let running = claim_readiness_pending_schedule(false, true, None, Some("Running"));
    let missing = claim_readiness_pending_schedule(false, false, None, Some("Pending"));
    assert(pending && !scheduled && !deleting && !running && !missing); // checks claim_readiness_pending_schedule_rule with claim_readiness::scheduler_ignores_stale_pod_conditions in claim_readiness::native_claim_readiness_preserves_scheduler_evidence
}

pub fn restart_belongs_to_the_same_pod() {
    proof { reveal_strlit("pod"); reveal_strlit("other"); }
    let newer = claim_readiness_restart(Some(("pod", 2)), "pod", 3);
    let same = claim_readiness_restart(Some(("pod", 2)), "pod", 2);
    let other = claim_readiness_restart(Some(("pod", 2)), "other", 3);
    let absent = claim_readiness_restart(None, "pod", 3);
    assert(newer && !same && !other && !absent); // checks claim_readiness_restart_rule with claim_readiness::restart_belongs_to_the_same_pod in claim_readiness::native_claim_readiness_preserves_restart_and_deadline
}

pub fn recheck_requires_timeout_and_positive_authority() {
    let allowed = claim_readiness_recheck_limit(true, Some(1));
    let equality = claim_readiness_recheck_limit(true, Some(0));
    let missing = claim_readiness_recheck_limit(true, None);
    let pending = claim_readiness_recheck_limit(false, Some(1));
    assert(allowed && !equality && !missing && !pending); // checks claim_readiness_recheck_limit_rule with claim_readiness::recheck_requires_timeout_and_positive_authority in claim_readiness::native_claim_readiness_preserves_restart_and_deadline
}

pub fn scheduler_selects_only_the_exact_refusal_condition() {
    proof { reveal_strlit("PodScheduled"); reveal_strlit("Ready"); reveal_strlit("False"); reveal_strlit("True"); }
    let scheduled = claim_readiness_pod_scheduled("PodScheduled", "False");
    let ready = claim_readiness_pod_scheduled("Ready", "False");
    let admitted = claim_readiness_pod_scheduled("PodScheduled", "True");
    assert(scheduled && !ready && !admitted); // checks claim_readiness_pod_scheduled_rule with claim_readiness::scheduler_selects_only_the_exact_refusal_condition in claim_readiness::native_claim_readiness_preserves_scheduler_evidence
}

pub fn unschedulable_refusal_requires_a_live_member() {
    proof { reveal_strlit("Unschedulable"); reveal_strlit("Other"); }
    let refused = claim_readiness_unschedulable(false, Some("Unschedulable"));
    let deleting = claim_readiness_unschedulable(true, Some("Unschedulable"));
    let absent = claim_readiness_unschedulable(false, None);
    let other = claim_readiness_unschedulable(false, Some("Other"));
    assert(refused && !deleting && !absent && !other); // checks claim_readiness_unschedulable_rule with claim_readiness::unschedulable_refusal_requires_a_live_member in claim_readiness::native_claim_readiness_preserves_scheduler_evidence
}

pub fn terminal_reasons_are_preserved_verbatim() {
    proof { reveal_strlit("CrashLoopBackOff"); reveal_strlit("ImagePullBackOff"); reveal_strlit("ErrImagePull"); reveal_strlit("CreateContainerConfigError"); reveal_strlit("InvalidImageName"); reveal_strlit("Other"); }
    let crash = claim_readiness_terminal("CrashLoopBackOff");
    let pull = claim_readiness_terminal("ImagePullBackOff");
    let failed = claim_readiness_terminal("ErrImagePull");
    let config = claim_readiness_terminal("CreateContainerConfigError");
    let image = claim_readiness_terminal("InvalidImageName");
    let other = claim_readiness_terminal("Other");
    assert(crash.is_some() && crash.unwrap()@ == "CrashLoopBackOff"@ && pull.is_some() && pull.unwrap()@ == "ImagePullBackOff"@ && failed.is_some() && failed.unwrap()@ == "ErrImagePull"@ && config.is_some() && config.unwrap()@ == "CreateContainerConfigError"@ && image.is_some() && image.unwrap()@ == "InvalidImageName"@ && other.is_none()); // checks claim_readiness_terminal_rule with claim_readiness::terminal_reasons_are_preserved_verbatim in claim_readiness::native_claim_readiness_preserves_scheduler_evidence
}

pub fn each_inactive_reason_is_independent() {
    proof { reveal_strlit("Failed"); reveal_strlit("Succeeded"); reveal_strlit("Running"); }
    let member = claim_readiness_inactive(true, false, None, false);
    let pod = claim_readiness_inactive(false, true, None, false);
    let failed = claim_readiness_inactive(false, false, Some("Failed"), false);
    let succeeded = claim_readiness_inactive(false, false, Some("Succeeded"), false);
    let container = claim_readiness_inactive(false, false, None, true);
    let live = claim_readiness_inactive(false, false, Some("Running"), false);
    assert(member && pod && failed && succeeded && container && !live); // checks claim_readiness_inactive_rule with claim_readiness::each_inactive_reason_is_independent in claim_readiness::native_claim_readiness_preserves_restart_and_deadline
}

pub fn readiness_requires_all_live_states() {
    let exact = claim_readiness_ready(true, false, true, true);
    let member = claim_readiness_ready(false, false, true, true);
    let deleted = claim_readiness_ready(true, true, true, true);
    let container = claim_readiness_ready(true, false, false, true);
    let stopped = claim_readiness_ready(true, false, true, false);
    assert(exact && !member && !deleted && !container && !stopped); // checks claim_readiness_ready_rule with claim_readiness::readiness_requires_all_live_states in claim_readiness::native_claim_readiness_preserves_scheduler_evidence
}

pub fn waiting_failure_uses_both_deletions_and_exact_reason() {
    let crash = claim_waiting_failure(false, false, Some("CrashLoopBackOff"));
    let blocked = claim_waiting_failure(false, false, Some("ImagePullBackOff"));
    let pod_deleting = claim_waiting_failure(false, true, Some("CrashLoopBackOff"));
    let member_deleting = claim_waiting_failure(true, false, Some("ImagePullBackOff"));
    let other = claim_waiting_failure(false, false, Some("ContainerCreating"));
    assert(crash is CrashLoop && blocked is ContainerBlocked && pod_deleting is None && member_deleting is None && other is None); // checks claim_waiting_failure_rule with claim_readiness::waiting_failure_uses_both_deletions_and_exact_reason in claim_readiness::readiness_checked_outcomes_keep_the_original_payloads
}

pub fn only_unavailability_omits_a_failed_binding() {
    let ready = claim_binding_observation::<u8, u8>(Ok(7));
    let unavailable = claim_binding_observation::<u8, u8>(Err(ClaimObservationError::Unavailable(9)));
    let capacity = claim_binding_observation::<u8, u8>(Err(ClaimObservationError::Capacity(11)));
    let refused = claim_binding_observation::<u8, u8>(Err(ClaimObservationError::Other(13)));
    assert(ready == Ok(Some(7)) && unavailable == Ok(None) && capacity == Err(11) && refused == Err(13)); // checks claim_binding_observation_rule with claim_readiness::only_unavailability_omits_a_failed_binding in claim_readiness::readiness_checked_outcomes_keep_the_original_payloads
}

pub fn a_recheck_at_the_deadline_is_too_late() {
    let ready = claim_recheck_on_time(Some(7u8), Some(1));
    let equal = claim_recheck_on_time(Some(7u8), Some(0));
    let late = claim_recheck_on_time(Some(7u8), None);
    let missing = claim_recheck_on_time(None::<u8>, Some(1));
    assert(ready == Some(7u8) && equal.is_none() && late.is_none() && missing.is_none()); // checks claim_recheck_on_time_rule with claim_readiness::a_recheck_at_the_deadline_is_too_late in claim_readiness::readiness_checked_outcomes_keep_the_original_payloads
}

pub fn inactive_requires_an_observed_sample_before_deadline() {
    let inactive = claim_recheck_inactive(true, Some(1));
    let live = claim_recheck_inactive(false, Some(1));
    let equality = claim_recheck_inactive(true, Some(0));
    let late = claim_recheck_inactive(true, None);
    assert(inactive && !live && !equality && !late); // checks claim_recheck_inactive_rule with claim_readiness::inactive_requires_an_observed_sample_before_deadline in claim_readiness::readiness_checked_outcomes_keep_the_original_payloads
}

pub fn recheck_preserves_each_public_outcome_and_original_failure() {
    let initial = Err::<u8, u8>(19);
    let timeout = claim_recheck_decision(initial, None);
    let inactive = claim_recheck_decision(initial, Some(ClaimRecheckObservation::Inactive));
    let ready = claim_recheck_decision(initial, Some(ClaimRecheckObservation::Binding(Ok(Some(7)))));
    let pending = claim_recheck_decision(initial, Some(ClaimRecheckObservation::Binding(Ok(None))));
    let unavailable = claim_recheck_decision(initial, Some(ClaimRecheckObservation::Binding(Err(ClaimObservationError::Unavailable(11)))));
    let capacity = claim_recheck_decision(initial, Some(ClaimRecheckObservation::Binding(Err(ClaimObservationError::Capacity(13)))));
    let refused = claim_recheck_decision(initial, Some(ClaimRecheckObservation::Binding(Err(ClaimObservationError::Other(17)))));
    assert(matches!(timeout, ClaimRecheckDecision::Timeout(Err(19))) && inactive is Inactive && matches!(ready, ClaimRecheckDecision::Ready(7)) && pending is Pending && matches!(unavailable, ClaimRecheckDecision::Unavailable(Err(19))) && matches!(capacity, ClaimRecheckDecision::Unavailable(Err(19))) && matches!(refused, ClaimRecheckDecision::Refused(17))); // checks claim_recheck_decision_rule with claim_readiness::recheck_preserves_each_public_outcome_and_original_failure in claim_readiness::readiness_checked_outcomes_keep_the_original_payloads
}

pub fn terminal_waiting_reason_requires_a_live_pod() {
    proof { reveal_strlit("ImagePullBackOff"); }
    let live = claim_live_terminal_reason(false, "ImagePullBackOff");
    let deleting = claim_live_terminal_reason(true, "ImagePullBackOff");
    assert(live.is_some() && live.unwrap()@ == "ImagePullBackOff"@ && deleting.is_none()); // checks claim_live_terminal_reason_rule with claim_readiness::terminal_waiting_reason_requires_a_live_pod in claim_readiness::readiness_checked_outcomes_keep_the_original_payloads
}

pub fn scheduler_uses_the_first_false_pod_scheduled_condition() {
    proof {
        reveal_strlit("PodScheduled"); reveal_strlit("Ready");
        reveal_strlit("True"); reveal_strlit("False");
    }
    let rows = [("PodScheduled", "True"), ("PodScheduled", "False"), ("PodScheduled", "False")];
    let wrong_kind = [("Ready", "False")];
    let first = claim_first_schedule_condition(&rows);
    let absent = claim_first_schedule_condition(&wrong_kind);
    let empty = claim_first_schedule_condition(&[]);
    assert(first == Some(1) && absent is None && empty is None); // checks claim_first_schedule_condition_rule with claim_readiness::scheduler_uses_the_first_false_pod_scheduled_condition in claim_readiness::claim_readiness_selects_first_matching_provider_row
}

pub fn runtime_container_uses_the_first_matching_name() {
    proof { reveal_strlit("runtime"); reveal_strlit("sidecar"); }
    let names = ["sidecar", "runtime", "runtime"];
    let other = ["sidecar"];
    let first = claim_first_runtime_container(&names);
    let absent = claim_first_runtime_container(&other);
    let empty = claim_first_runtime_container(&[]);
    assert(first == Some(1) && absent is None && empty is None); // checks claim_first_runtime_container_rule with claim_readiness::runtime_container_uses_the_first_matching_name in claim_readiness::claim_readiness_selects_first_matching_provider_row
}


}
