verus! {

pub open spec fn native_claim_fence_annotations_rule(
    fence: Option<NativeClaimFence<'_>>, annotations: Option<NativeClaimFenceAnnotations<'_>>,
) -> bool {
    match fence {
        None => annotations is None,
        Some(fence) => {
            let fields = annotations.unwrap();
            &&& annotations is Some
            &&& fields.op_id == ("cma/op-id", fence.op_id)
            &&& fields.op_fence == ("cma/op-fence", fence.op_fence)
            &&& fields.claim_key == ("cma/pool-claim-key", fence.claim_key)
        }
    }
}

pub open spec fn pool_definition_fence_rule(
    fence: Option<u64>,
    result: Option<(&'static str, u64)>,
) -> bool {
    match fence {
        Some(fence) => result == Some(("cma/pool-op-fence", fence)),
        None => result == None,
    }
}

pub open spec fn pool_sandbox_selector_template_rule<P>(
    policy: Option<&P>,
    template_name: &str,
    result: Option<&str>,
) -> bool {
    match policy {
        Some(_) => result == Some(template_name),
        None => result == None,
    }
}

pub open spec fn pool_template_network_rule<P>(
    static_mode: bool,
    policy: Option<&P>,
    result: PoolTemplateNetwork<'_, P>,
) -> bool {
    if static_mode {
        result == PoolTemplateNetwork::Static(policy)
    } else {
        match policy {
            Some(policy) => result == PoolTemplateNetwork::Managed(policy),
            None => result == PoolTemplateNetwork::Default,
        }
    }
}

pub open spec fn native_template_home_rule(
    mode: HomeClaimMode, cpu_millis: u32, memory_mib: u32, result: NativeTemplateHome,
) -> bool {
    if mode is LegacySnapshot {
        result.mount_path == "/home/cma" && result.initializer is None
    } else {
        let initializer = result.initializer.unwrap();
        &&& result.initializer is Some
        &&& if mode is NativeVctFullHome {
            result.mount_path == "/home" && initializer.layout == "native-vct-full-home-v2"
                && initializer.command == "--initialize-home-tree"
        } else {
            result.mount_path == "/home/cma" && initializer.layout == "native-vct-empty-v1"
                && initializer.command == "--initialize-home"
        }
        &&& initializer.cpu_millis == if cpu_millis >= 100 { cpu_millis } else { 100 }
        &&& initializer.memory_mib == if memory_mib >= 64 { memory_mib } else { 64 }
    }
}

pub open spec fn pool_admission_open_rule(retiring: bool, cold_retiring: bool, result: bool) -> bool {
    !result <==> retiring || cold_retiring
}

pub open spec fn pool_target_admission_rule(replicas: u32, markers: (bool, bool), result: bool) -> bool {
    !result <==> replicas > 0 && (markers.0 || markers.1)
}

pub open spec fn pool_target_same_uid(original: Option<&str>, observed: Option<&str>) -> bool {
    match original {
        Some(uid) => observed is Some && observed.unwrap()@ == uid@,
        None => observed is None,
    }
}

pub open spec fn pool_target_uid_rule(original: Option<&str>, observed: Option<&str>, result: bool) -> bool {
    result <==> pool_target_same_uid(original, observed)
}

pub open spec fn pool_target_recovery_rule(
    original: Option<&str>,
    observed: Option<&str>,
    verified: Option<bool>,
    result: bool,
) -> bool {
    result <==> verified == Some(true) && pool_target_same_uid(original, observed)
}

pub open spec fn pool_target_needs_patch_rule(original: u32, desired: u32, result: bool) -> bool {
    !result <==> original == desired
}

pub open spec fn pool_resize_check_seed_rule(
    replicas: u32,
    resources_present: bool,
    configuration_drift: bool,
    result: bool,
) -> bool {
    !result <==> replicas == 0 || (!resources_present && !configuration_drift)
}

pub open spec fn pool_seed_identity_rule(
    expected_uid: &str,
    uid: Option<&str>,
    deleting: bool,
    format: Option<&str>,
    ready: Option<bool>,
    result: bool,
) -> bool {
    result <==> uid is Some && uid.unwrap()@ == expected_uid@
        && !deleting && format is Some && format.unwrap()@ == "1"@
        && ready == Some(true)
}

pub open spec fn pool_reconcile_create_reply_rule<T, E>(
    reply: Result<T, E>,
    result: Result<PoolReconcileCreate<T>, E>,
) -> bool {
    match reply {
        Ok(actual) => result == Ok(PoolReconcileCreate::Acknowledged(actual)),
        Err(error) => result == Err(error),
    }
}

pub open spec fn pool_create_readback_rule<T, E>(
    create_error: E,
    observed: Result<Option<T>, E>,
    result: Result<T, E>,
) -> bool {
    match observed {
        Ok(Some(actual)) => result == Ok(actual),
        Ok(None) => result == Err(create_error),
        Err(read_error) => result == Err(read_error),
    }
}

pub open spec fn bound_pool_spec_result_rule<E>(
    specs: Result<(), E>,
    retiring: bool,
    cold_retiring: bool,
    result: Result<(), BoundPoolSpecError<E>>,
) -> bool {
    match specs {
        Ok(()) => result == Ok(()),
        Err(error) => {
            if retiring || cold_retiring {
                result == Err(BoundPoolSpecError::Retiring)
            } else {
                result == Err(BoundPoolSpecError::Verification(error))
            }
        }
    }
}

pub open spec fn bound_pool_read_order_rule<T, P, E>(
    template: Result<Option<T>, E>,
    pool: Result<Option<P>, E>,
    result: Result<(Option<T>, Option<P>), E>,
) -> bool {
    match template {
        Err(error) => result == Err(error),
        Ok(template) => match pool {
            Err(error) => result == Err(error),
            Ok(pool) => result == Ok((template, pool)),
        },
    }
}

pub open spec fn bound_surviving_pool_rule(
    template_present: bool,
    markers: (bool, bool),
    result: bool,
) -> bool {
    !result <==> !template_present && (markers.0 || markers.1)
}

pub open spec fn bound_zero_live_pair_rule<P, T>(
    pool: Option<(P, bool)>,
    template: Option<(T, bool)>,
    result: Option<(P, T)>,
) -> bool {
    if pool is Some && template is Some && !pool.unwrap().1 && !template.unwrap().1 {
        result == Some((pool.unwrap().0, template.unwrap().0))
    } else {
        result is None
    }
}

pub open spec fn bound_zero_status_rule(
    expected: BoundPoolIdentity<'_>,
    actual: BoundPoolIdentity<'_>,
    same_spec: bool,
    same_policy: bool,
    observed: bool,
    desired: u32,
    ready: u32,
    result: bool,
) -> bool {
    !result <==> expected.pool_name@ != actual.pool_name@
        || expected.pool_uid@ != actual.pool_uid@
        || expected.template_name@ != actual.template_name@
        || expected.template_uid@ != actual.template_uid@
        || expected.config_digest@ != actual.config_digest@
        || !same_spec || !same_policy || !observed || desired != 0 || ready != 0
}

pub open spec fn fenced_pool_target_rule(
    current: u32,
    target: u32,
    observed_fence: Option<u64>,
    held_fence: u64,
    can_reread: bool,
    result: FencedPoolTargetAction,
) -> bool {
    if current != target || observed_fence is None || observed_fence.unwrap() > held_fence {
        result == FencedPoolTargetAction::Patch
    } else if can_reread && observed_fence.unwrap() < held_fence {
        result == FencedPoolTargetAction::Reread
    } else {
        result == FencedPoolTargetAction::Keep
    }
}

pub open spec fn fenced_pool_patch_error_rule(
    status: Option<u16>,
    can_reread: bool,
    result: FencedPoolPatchErrorAction,
) -> bool {
    if can_reread && (status == Some(404) || status == Some(409) || status == Some(412)) {
        result == FencedPoolPatchErrorAction::Reread
    } else if status == Some(412) {
        result == FencedPoolPatchErrorAction::PreconditionFailed
    } else {
        result == FencedPoolPatchErrorAction::ProviderError
    }
}

pub open spec fn pool_retirement_identity_rule(
    expected: ExpectedPoolRetirement<'_>,
    observed: ObservedPoolRetirement<'_>,
    result: PoolRetirementIdentity,
) -> bool {
    if !pool_target_same_uid(Some(expected.namespace), observed.namespace)
        || !pool_target_same_uid(Some(expected.owner), observed.owner)
    {
        result == PoolRetirementIdentity::Foreign
    } else if expected.uid is Some && !pool_target_same_uid(expected.uid, observed.uid) {
        result == PoolRetirementIdentity::Replaced
    } else if !pool_target_same_uid(Some(expected.kind), observed.kind)
        || !pool_target_same_uid(Some(expected.config_digest), observed.config_digest)
    {
        result == PoolRetirementIdentity::DefinitionMismatch
    } else {
        result == PoolRetirementIdentity::Original
    }
}

pub open spec fn named_pool_delete_write_rule<T>(deletion: Option<T>, result: bool) -> bool {
    !result <==> deletion is Some
}

pub open spec fn named_pool_delete_rule<E>(
    reply: Result<(), (Option<u16>, E)>,
    result: Result<bool, NamedPoolDeleteError<E>>,
) -> bool {
    match reply {
        Ok(()) => result == Ok(true),
        Err((code, error)) => {
            if code == Some(404) {
                result == Ok(false)
            } else if code == Some(412) {
                result == Err(NamedPoolDeleteError::PreconditionFailed)
            } else {
                result == Err(NamedPoolDeleteError::Failure(error))
            }
        },
    }
}

pub open spec fn pool_removal_observation_rule<P, T, E>(
    pool: Result<Option<P>, E>,
    template: Result<Option<T>, E>,
    result: Result<PoolRemovalStatus, E>,
) -> bool {
    match (pool, template) {
        (Err(error), _) => result == Err(error),
        (Ok(Some(_)), _) => result == Ok(PoolRemovalStatus::PendingPoolDeletion),
        (Ok(None), Err(error)) => result == Err(error),
        (Ok(None), Ok(Some(_))) => result == Ok(PoolRemovalStatus::PendingTemplateDeletion),
        (Ok(None), Ok(None)) => result == Ok(PoolRemovalStatus::Removed),
    }
}

pub open spec fn cached_pool_retirement_rule<'a>(
    expected_uid: Option<&str>,
    uid: Option<&'a str>,
    deleting: bool,
    result: CachedPoolRetirement<'a>,
) -> bool {
    if expected_uid is Some && !pool_target_same_uid(expected_uid, uid) {
        result == CachedPoolRetirement::ReadLive
    } else if deleting {
        result == CachedPoolRetirement::Pending
    } else if uid is Some && uid.unwrap()@.len() > 0 {
        result == CachedPoolRetirement::Delete(uid.unwrap())
    } else {
        result == CachedPoolRetirement::ReadLive
    }
}

pub open spec fn cached_pool_delete_rule<E>(
    reply: Result<(), (Option<u16>, E)>,
    result: Result<CachedPoolDelete, E>,
) -> bool {
    match reply {
        Ok(()) => result == Ok(CachedPoolDelete::Pending),
        Err((code, error)) => {
            if code == Some(404) {
                result == Ok(CachedPoolDelete::Absent)
            } else if code == Some(409) || code == Some(412) {
                result == Ok(CachedPoolDelete::ReadLive)
            } else {
                result == Err(error)
            }
        },
    }
}

pub open spec fn pool_watch_absent_rule(synced: bool, present: bool, result: bool) -> bool {
    !result <==> !synced || present
}

pub open spec fn pool_watch_removed_rule(
    present: bool,
    expected_uid: Option<&str>,
    removed_uid: Option<&str>,
    result: bool,
) -> bool {
    result <==> !present && expected_uid is Some && pool_target_same_uid(expected_uid, removed_uid)
}

pub open spec fn pool_watch_deleting_rule(
    expected_uid: Option<&str>,
    deleting_uid: Option<&str>,
    result: bool,
) -> bool {
    result <==> deleting_uid is Some
        && (expected_uid is None || pool_target_same_uid(expected_uid, deleting_uid))
}

pub open spec fn pool_watch_requires_get_rule(absence: Option<(bool, Option<bool>)>, result: bool) -> bool {
    result <==> absence is Some
        && (!absence.unwrap().0 || absence.unwrap().1 != Some(true))
}

pub open spec fn pool_reconcile_fence_rule(op_id_bytes: usize, fence: u64, result: bool) -> bool {
    !result <==> op_id_bytes == 0 || op_id_bytes > 128 || fence == 0
}

pub open spec fn pool_definition_observation_rule<T>(
    cached: Option<Option<T>>,
    result: PoolDefinitionObservation<T>,
) -> bool {
    if cached is Some {
        result == PoolDefinitionObservation::Cached(cached.unwrap())
    } else {
        result == PoolDefinitionObservation::ReadLive
    }
}

}
