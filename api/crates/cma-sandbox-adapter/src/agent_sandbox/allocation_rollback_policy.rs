#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("allocation_rollback_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rollback_runtime_claims_controller_rule(runtime_name, recorded_name, result)))]
pub fn rollback_runtime_claims_controller(runtime_name: &str, recorded_name: &str) -> bool {
    runtime_name == recorded_name
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rollback_bound_runtime_matches_rule(runtime_name, runtime_uid, name, uid, result)))]
pub fn rollback_bound_runtime_matches(
    runtime_name: &str,
    runtime_uid: &str,
    name: &str,
    uid: &str,
) -> bool {
    runtime_name == name && runtime_uid == uid
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rollback_refused_without_identity_rule(has_object, has_runtime, result)))]
pub fn rollback_refused_without_identity(has_object: bool, has_runtime: bool) -> bool {
    !has_object && !has_runtime
}

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RollbackAllocationFields<'a> {
    pub scope: &'a str,
    pub namespace: &'a str,
    pub sandbox_id: &'a str,
    pub allocation_id: &'a str,
    pub operation_id: &'a str,
    pub originating_fence: u64,
    pub runtime_generation: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rollback_within_original_allocation_rule(sandbox, observed, expected, valid_name, result)))]
pub fn rollback_within_original_allocation(
    sandbox: bool,
    observed: RollbackAllocationFields<'_>,
    expected: RollbackAllocationFields<'_>,
    valid_name: bool,
) -> bool {
    sandbox
        && observed.scope == expected.scope
        && observed.namespace == expected.namespace
        && observed.sandbox_id == expected.sandbox_id
        && observed.allocation_id == expected.allocation_id
        && observed.operation_id == expected.operation_id
        && observed.originating_fence == expected.originating_fence
        && observed.runtime_generation == expected.runtime_generation
        && valid_name
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rollback_refused_row_current_rule(comparison, result)))]
pub fn rollback_refused_row_current(comparison: Option<bool>) -> bool {
    matches!(comparison, Some(true))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rollback_live_post_current_rule(post_matches, observed_uid, expected_uid, result)))]
pub fn rollback_live_post_current(
    post_matches: Option<bool>,
    observed_uid: Option<&str>,
    expected_uid: &str,
) -> bool {
    matches!(post_matches, Some(true)) && matches!(observed_uid, Some(uid) if uid == expected_uid)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RollbackDirectRuntime<'a, R> {
    None,
    Direct(R),
    CheckName(&'a str, R),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rollback_direct_runtime_rule(controller, claim_present, runtime, result)))]
pub fn rollback_direct_runtime<'a, R>(
    controller: Option<&'a str>,
    claim_present: bool,
    runtime: Option<R>,
) -> RollbackDirectRuntime<'a, R> {
    match (controller, runtime) {
        (Some(name), Some(runtime)) if claim_present => {
            RollbackDirectRuntime::CheckName(name, runtime)
        }
        (Some(_), Some(runtime)) => RollbackDirectRuntime::Direct(runtime),
        _ => RollbackDirectRuntime::None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RollbackClaimRoute<C, T, R> {
    DirectOnly,
    Pending,
    CheckNative(C, T, Option<R>),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rollback_claim_route_rule(claim, target, runtime, runtime_is_direct, result)))]
pub fn rollback_claim_route<C, T, R>(
    claim: Option<C>,
    target: Option<T>,
    runtime: Option<R>,
    runtime_is_direct: bool,
) -> RollbackClaimRoute<C, T, R> {
    match (claim, target) {
        (Some(claim), Some(target)) => RollbackClaimRoute::CheckNative(
            claim,
            target,
            if runtime_is_direct { None } else { runtime },
        ),
        (None, None) => RollbackClaimRoute::DirectOnly,
        _ => RollbackClaimRoute::Pending,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rollback_finish_native_rule(direct, native, result)))]
pub fn rollback_finish_native<D, N>(
    direct: Option<D>,
    native: Option<N>,
) -> Option<(Option<D>, N)> {
    match native {
        Some(native) => Some((direct, native)),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rollback_controller_scope_matches_rule(sandbox, generation, original_sandbox, original_generation, result)))]
pub fn rollback_controller_scope_matches(
    sandbox: Option<&str>,
    generation: Option<&str>,
    original_sandbox: &str,
    original_generation: &str,
) -> bool {
    matches!((sandbox, generation), (Some(sandbox), Some(generation))
        if sandbox == original_sandbox && generation == original_generation)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rollback_pod_closes_absence_rule(namespace, expected_namespace, pod_name, name, tracking, expected_tracking, result)))]
pub fn rollback_pod_closes_absence(
    namespace: Option<&str>,
    expected_namespace: &str,
    pod_name: &str,
    name: &str,
    tracking: Option<&str>,
    expected_tracking: &str,
) -> bool {
    !matches!(namespace, Some(namespace) if namespace == expected_namespace)
        || pod_name == name
        || matches!(tracking, Some(tracking) if tracking == expected_tracking)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rollback_pod_owner_matches_rule(owner_kind, owner_name, name, result)))]
pub fn rollback_pod_owner_matches(owner_kind: &str, owner_name: &str, name: &str) -> bool {
    owner_kind == "Sandbox" && owner_name == name
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rollback_requires_delete_rule(deleting, result)))]
pub fn rollback_requires_delete(deleting: bool) -> bool {
    !deleting
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rollback_tolerates_delete_code_rule(code, result)))]
pub fn rollback_tolerates_delete_code(code: u16) -> bool {
    code == 404
}
