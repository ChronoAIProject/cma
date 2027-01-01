verus! {

pub open spec fn rollback_runtime_claims_controller_rule(
    runtime_name: &str, recorded_name: &str, result: bool,
) -> bool {
    result <==> runtime_name@ == recorded_name@
}

pub open spec fn rollback_bound_runtime_matches_rule(
    runtime_name: &str, runtime_uid: &str, name: &str, uid: &str, result: bool,
) -> bool {
    result <==> runtime_name@ == name@ && runtime_uid@ == uid@
}

pub open spec fn rollback_refused_without_identity_rule(
    has_object: bool, has_runtime: bool, result: bool,
) -> bool {
    result <==> !has_object && !has_runtime
}

pub open spec fn rollback_within_original_allocation_rule(
    sandbox: bool, observed: RollbackAllocationFields<'_>, expected: RollbackAllocationFields<'_>,
    valid_name: bool, result: bool,
) -> bool {
    result <==> sandbox && valid_name
        && (observed.scope@, observed.namespace@) == (expected.scope@, expected.namespace@)
        && (observed.sandbox_id@, observed.allocation_id@, observed.operation_id@)
            == (expected.sandbox_id@, expected.allocation_id@, expected.operation_id@)
        && observed.originating_fence == expected.originating_fence
        && observed.runtime_generation == expected.runtime_generation
}

pub open spec fn rollback_controller_scope_matches_rule(
    sandbox: Option<&str>, generation: Option<&str>,
    original_sandbox: &str, original_generation: &str, result: bool,
) -> bool {
    result <==> match (sandbox, generation) {
        (Some(sandbox), Some(generation)) => sandbox@ == original_sandbox@ && generation@ == original_generation@,
        _ => false,
    }
}

pub open spec fn rollback_refused_row_current_rule(comparison: Option<bool>, result: bool) -> bool {
    result <==> comparison == Some(true)
}

pub open spec fn rollback_live_post_current_rule(
    post_matches: Option<bool>, observed_uid: Option<&str>, expected_uid: &str, result: bool,
) -> bool {
    result <==> post_matches == Some(true) && match observed_uid {
        Some(uid) => uid@ == expected_uid@,
        None => false,
    }
}

pub open spec fn rollback_direct_runtime_rule<R>(
    controller: Option<&str>, claim_present: bool, runtime: Option<R>,
    result: RollbackDirectRuntime<'_, R>,
) -> bool {
    match result {
        RollbackDirectRuntime::None => controller is None || runtime is None,
        RollbackDirectRuntime::Direct(value) => controller is Some && !claim_present && runtime == Some(value),
        RollbackDirectRuntime::CheckName(name, value) => claim_present && controller == Some(name) && runtime == Some(value),
    }
}

pub open spec fn rollback_claim_route_rule<C, T, R>(
    claim: Option<C>, target: Option<T>, runtime: Option<R>, runtime_is_direct: bool,
    result: RollbackClaimRoute<C, T, R>,
) -> bool {
    match result {
        RollbackClaimRoute::DirectOnly => claim is None && target is None,
        RollbackClaimRoute::Pending => (claim is Some) != (target is Some),
        RollbackClaimRoute::CheckNative(post, retained, native_runtime) =>
            claim == Some(post) && target == Some(retained)
            && native_runtime == if runtime_is_direct { None } else { runtime },
    }
}

pub open spec fn rollback_finish_native_rule<D, N>(
    direct: Option<D>, native: Option<N>, result: Option<(Option<D>, N)>,
) -> bool {
    match result {
        Some((saved_direct, saved_native)) => direct == saved_direct && native == Some(saved_native),
        None => native is None,
    }
}

pub open spec fn rollback_pod_closes_absence_rule(
    namespace: Option<&str>, expected_namespace: &str, pod_name: &str, name: &str,
    tracking: Option<&str>, expected_tracking: &str, result: bool,
) -> bool {
    let foreign_namespace = match namespace {
        Some(namespace) => namespace@ != expected_namespace@,
        None => true,
    };
    let same_tracking = match tracking {
        Some(tracking) => tracking@ == expected_tracking@,
        None => false,
    };
    result <==> foreign_namespace || pod_name@ == name@ || same_tracking
}

pub open spec fn rollback_pod_owner_matches_rule(
    owner_kind: &str, owner_name: &str, name: &str, result: bool,
) -> bool {
    result <==> owner_kind@ == "Sandbox"@ && owner_name@ == name@
}

pub open spec fn rollback_requires_delete_rule(deleting: bool, result: bool) -> bool {
    result <==> !deleting
}

pub open spec fn rollback_tolerates_delete_code_rule(code: u16, result: bool) -> bool {
    result <==> code == 404
}

}
