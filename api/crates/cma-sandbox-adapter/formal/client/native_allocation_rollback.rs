use cma_sandbox_adapter::allocation_rollback_policy::*;
use vstd::prelude::*;

verus! {

pub fn original_runtime_name_selects_its_controller() {
    proof { reveal_strlit("controller"); reveal_strlit("other"); }
    let original = rollback_runtime_claims_controller("controller", "controller");
    let other = rollback_runtime_claims_controller("other", "controller");
    assert(original && !other); // checks rollback_runtime_claims_controller_rule with native_allocation_rollback::original_runtime_name_selects_its_controller in native_allocation_rollback::rollback_observations_keep_original_scope_and_identity
}

pub fn bound_runtime_keeps_the_original_controller_name_and_uid() {
    proof { reveal_strlit("controller"); reveal_strlit("uid"); reveal_strlit("other"); }
    let original = rollback_bound_runtime_matches("controller", "uid", "controller", "uid");
    let other_name = rollback_bound_runtime_matches("other", "uid", "controller", "uid");
    let other_uid = rollback_bound_runtime_matches("controller", "other", "controller", "uid");
    assert(original && !other_name && !other_uid); // checks rollback_bound_runtime_matches_rule with native_allocation_rollback::bound_runtime_keeps_the_original_controller_name_and_uid in native_allocation_rollback::rollback_observations_keep_original_scope_and_identity
}

pub fn refusal_finality_requires_an_unbound_allocation() {
    let unbound = rollback_refused_without_identity(false, false);
    let retained = rollback_refused_without_identity(true, false);
    let bound = rollback_refused_without_identity(false, true);
    assert(unbound && !retained && !bound); // checks rollback_refused_without_identity_rule with native_allocation_rollback::refusal_finality_requires_an_unbound_allocation in native_allocation_rollback::rollback_observations_keep_original_scope_and_identity
}

pub fn rollback_pins_resource_scope_namespace_allocation_and_name() {
    proof { reveal_strlit("scope"); reveal_strlit("namespace"); reveal_strlit("sandbox"); reveal_strlit("allocation"); reveal_strlit("operation"); reveal_strlit("other"); }
    let expected = RollbackAllocationFields { scope: "scope", namespace: "namespace", sandbox_id: "sandbox", allocation_id: "allocation", operation_id: "operation", originating_fence: 7, runtime_generation: 3 };
    let original = rollback_within_original_allocation(true, expected, expected, true);
    let wrong_resource = rollback_within_original_allocation(false, expected, expected, true);
    let wrong_scope = rollback_within_original_allocation(true, RollbackAllocationFields { scope: "other", ..expected }, expected, true);
    let wrong_namespace = rollback_within_original_allocation(true, RollbackAllocationFields { namespace: "other", ..expected }, expected, true);
    let wrong_sandbox = rollback_within_original_allocation(true, RollbackAllocationFields { sandbox_id: "other", ..expected }, expected, true);
    let wrong_allocation = rollback_within_original_allocation(true, RollbackAllocationFields { allocation_id: "other", ..expected }, expected, true);
    let wrong_operation = rollback_within_original_allocation(true, RollbackAllocationFields { operation_id: "other", ..expected }, expected, true);
    let wrong_fence = rollback_within_original_allocation(true, RollbackAllocationFields { originating_fence: 8, ..expected }, expected, true);
    let wrong_generation = rollback_within_original_allocation(true, RollbackAllocationFields { runtime_generation: 4, ..expected }, expected, true);
    let wrong_name = rollback_within_original_allocation(true, expected, expected, false);
    assert(original && !wrong_resource && !wrong_scope && !wrong_namespace && !wrong_sandbox && !wrong_allocation && !wrong_operation && !wrong_fence && !wrong_generation && !wrong_name); // checks rollback_within_original_allocation_rule with native_allocation_rollback::rollback_pins_resource_scope_namespace_allocation_and_name in native_allocation_rollback::rollback_observations_keep_original_scope_and_identity
}

pub fn refused_rollback_requires_the_same_retained_row() {
    let current = rollback_refused_row_current(Some(true));
    let changed = rollback_refused_row_current(Some(false));
    let absent = rollback_refused_row_current(None);
    assert(current && !changed && !absent); // checks rollback_refused_row_current_rule with native_allocation_rollback::refused_rollback_requires_the_same_retained_row in native_allocation_rollback::rollback_observations_keep_original_scope_and_identity
}

pub fn live_rollback_requires_the_same_post_and_observed_uid() {
    proof { reveal_strlit("uid"); reveal_strlit("other"); }
    let current = rollback_live_post_current(Some(true), Some("uid"), "uid");
    let changed_post = rollback_live_post_current(Some(false), Some("uid"), "uid");
    let missing_post = rollback_live_post_current(None, None, "uid");
    let changed_uid = rollback_live_post_current(Some(true), Some("other"), "uid");
    let missing_uid = rollback_live_post_current(Some(true), None, "uid");
    assert(current && !changed_post && !missing_post && !changed_uid && !missing_uid); // checks rollback_live_post_current_rule with native_allocation_rollback::live_rollback_requires_the_same_post_and_observed_uid in native_allocation_rollback::rollback_observations_keep_original_scope_and_identity
}

pub fn rollback_checks_a_runtime_name_only_with_both_posts() {
    proof { reveal_strlit("controller"); }
    let mixed = rollback_direct_runtime(Some("controller"), true, Some(7u8));
    let direct_only = rollback_direct_runtime(Some("controller"), false, Some(7u8));
    let claim_only = rollback_direct_runtime(None, true, Some(7u8));
    let unbound = rollback_direct_runtime::<u8>(Some("controller"), true, None);
    let mixed_matches = match mixed {
        RollbackDirectRuntime::CheckName(name, runtime) => name == "controller" && runtime == 7,
        _ => false,
    };
    let direct_matches = match direct_only {
        RollbackDirectRuntime::Direct(runtime) => runtime == 7,
        _ => false,
    };
    assert(mixed_matches && direct_matches && claim_only is None && unbound is None); // checks rollback_direct_runtime_rule with native_allocation_rollback::rollback_checks_a_runtime_name_only_with_both_posts in native_allocation_rollback::rollback_routes_preserve_each_original_receipt
}

pub fn rollback_keeps_an_unattributed_runtime_with_the_native_claim() {
    let native = rollback_claim_route(Some(1u8), Some(2u8), Some(3u8), false);
    let mixed = rollback_claim_route(Some(1u8), Some(2u8), Some(3u8), true);
    let missing_post = rollback_claim_route(None::<u8>, Some(2u8), Some(3u8), false);
    let missing_target = rollback_claim_route(Some(1u8), None::<u8>, Some(3u8), false);
    let direct_only = rollback_claim_route(None::<u8>, None::<u8>, Some(3u8), true);
    let native_matches = match native {
        RollbackClaimRoute::CheckNative(claim, target, runtime) => {
            claim == 1 && target == 2 && runtime == Some(3)
        }
        _ => false,
    };
    let mixed_matches = match mixed {
        RollbackClaimRoute::CheckNative(claim, target, runtime) => {
            claim == 1 && target == 2 && runtime.is_none()
        }
        _ => false,
    };
    assert(native_matches && mixed_matches && missing_post is Pending && missing_target is Pending && direct_only is DirectOnly); // checks rollback_claim_route_rule with native_allocation_rollback::rollback_keeps_an_unattributed_runtime_with_the_native_claim in native_allocation_rollback::rollback_routes_preserve_each_original_receipt
}

pub fn rollback_merges_only_after_native_finality_and_preserves_both_inputs() {
    let mixed = rollback_finish_native(Some(5u8), Some(7u8));
    let native = rollback_finish_native(None::<u8>, Some(7u8));
    let pending = rollback_finish_native(Some(5u8), None::<u8>);
    assert(mixed == Some((Some(5), 7)) && native == Some((None, 7)) && pending.is_none()); // checks rollback_finish_native_rule with native_allocation_rollback::rollback_merges_only_after_native_finality_and_preserves_both_inputs in native_allocation_rollback::rollback_routes_preserve_each_original_receipt
}

pub fn controller_scope_matches_both_original_annotations() {
    proof { reveal_strlit("sandbox"); reveal_strlit("7"); reveal_strlit("other"); }
    let original = rollback_controller_scope_matches(Some("sandbox"), Some("7"), "sandbox", "7");
    let wrong_sandbox = rollback_controller_scope_matches(Some("other"), Some("7"), "sandbox", "7");
    let wrong_generation = rollback_controller_scope_matches(Some("sandbox"), Some("other"), "sandbox", "7");
    let missing = rollback_controller_scope_matches(Some("sandbox"), None, "sandbox", "7");
    assert(original && !wrong_sandbox && !wrong_generation && !missing); // checks rollback_controller_scope_matches_rule with native_allocation_rollback::controller_scope_matches_both_original_annotations in native_allocation_rollback::rollback_observations_keep_original_scope_and_identity
}

pub fn pod_scope_name_and_tracking_each_can_refuse_absence() {
    proof { reveal_strlit("namespace"); reveal_strlit("pod"); reveal_strlit("hash"); reveal_strlit("other"); }
    let unrelated = rollback_pod_closes_absence(Some("namespace"), "namespace", "other", "pod", None, "hash");
    let wrong_scope = rollback_pod_closes_absence(Some("other"), "namespace", "other", "pod", None, "hash");
    let absent_scope = rollback_pod_closes_absence(None, "namespace", "other", "pod", None, "hash");
    let named = rollback_pod_closes_absence(Some("namespace"), "namespace", "pod", "pod", None, "hash");
    let tracking_match = rollback_pod_closes_absence(Some("namespace"), "namespace", "other", "pod", Some("hash"), "hash");
    assert(!unrelated && wrong_scope && absent_scope && named && tracking_match); // checks rollback_pod_closes_absence_rule with native_allocation_rollback::pod_scope_name_and_tracking_each_can_refuse_absence in native_allocation_rollback::rollback_pod_read_does_not_prove_absence_when_related
}

pub fn pod_owner_names_the_original_native_controller() {
    proof { reveal_strlit("Sandbox"); reveal_strlit("claim"); reveal_strlit("other"); }
    let owned = rollback_pod_owner_matches("Sandbox", "claim", "claim");
    let wrong_kind = rollback_pod_owner_matches("other", "claim", "claim");
    let wrong_name = rollback_pod_owner_matches("Sandbox", "other", "claim");
    assert(owned && !wrong_kind && !wrong_name); // checks rollback_pod_owner_matches_rule with native_allocation_rollback::pod_owner_names_the_original_native_controller in native_allocation_rollback::rollback_pod_read_does_not_prove_absence_when_related
}

pub fn delete_is_needed_only_before_provider_deletion() {
    let original = rollback_requires_delete(false);
    let deleting = rollback_requires_delete(true);
    assert(original && !deleting); // checks rollback_requires_delete_rule with native_allocation_rollback::delete_is_needed_only_before_provider_deletion in native_allocation_rollback::rollback_deletes_only_the_one_observed_controller
}

pub fn only_provider_not_found_is_a_settled_delete() {
    let missing = rollback_tolerates_delete_code(404);
    let conflict = rollback_tolerates_delete_code(409);
    let provider_error = rollback_tolerates_delete_code(503);
    assert(missing && !conflict && !provider_error); // checks rollback_tolerates_delete_code_rule with native_allocation_rollback::only_provider_not_found_is_a_settled_delete in native_allocation_rollback::rollback_deletes_only_the_one_observed_controller
}

}
