verus! {

pub open spec fn lifecycle_create_rule<'a>(journaled: bool, key: Option<&'a str>, result: CreateAuthority<'a>) -> bool {
    result == match (journaled, key) {
        (true, Some(key)) => CreateAuthority::Journaled(key),
        (true, None) => CreateAuthority::Missing,
        (false, key) => CreateAuthority::Ordinary(key),
    }
}

pub open spec fn lifecycle_resource_rule(name: &str, expected: &str, result: bool) -> bool {
    result == (name@ == expected@)
}

pub open spec fn lifecycle_member_rule(observed: Option<&str>, expected: &str, result: bool) -> bool {
    result == match observed { Some(value) => value@ == expected@, None => false }
}

pub open spec fn lifecycle_mode_rule(suspended: bool, result: &str) -> bool {
    result@ == if suspended { "Suspended"@ } else { "Running"@ }
}

pub open spec fn lifecycle_incarnation_rule(
    observed: LifecycleIncarnation<'_>, retained: LifecycleIncarnation<'_>, result: bool,
) -> bool {
    result <==> (observed.scope@, observed.namespace@, observed.name@, observed.uid@)
        == (retained.scope@, retained.namespace@, retained.name@, retained.uid@)
        && observed.generation == retained.generation
        && observed.identity_digest@ == retained.identity_digest@
}

pub open spec fn lifecycle_annotation_rule(
    key: &str, spec_key: &str, observed: Option<&str>, expected: &str, result: bool,
) -> bool {
    result <==> key@ == spec_key@ || match observed {
        Some(value) => value@ == expected@,
        None => false,
    }
}

pub open spec fn lifecycle_named_create_rule<T>(
    observed: Option<T>, receipted: bool, result: LifecycleCreatePlan<T>,
) -> bool {
    match result {
        LifecycleCreatePlan::Reuse(object) => !receipted && observed == Some(object),
        LifecycleCreatePlan::Post => observed is None,
        LifecycleCreatePlan::ExistingRefusal => receipted && observed is Some,
    }
}

pub open spec fn lifecycle_create_response_rule<T, E>(
    replied: Result<T, E>, receipted: bool, result: LifecyclePostResult<T, E>,
) -> bool {
    match result {
        LifecyclePostResult::Applied(object) => replied == Ok(object),
        LifecyclePostResult::ReadOriginal(error) => !receipted && replied == Err(error),
        LifecyclePostResult::Failed(error) => receipted && replied == Err(error),
    }
}

pub open spec fn lifecycle_missing_delete_rule(code: u16, result: bool) -> bool {
    result == (code == 404)
}

pub open spec fn lifecycle_metadata_rule(
    name: &str, expected_name: &str, deleting: bool,
    upgrade: Option<&str>, expected_upgrade: Option<&str>, result: bool,
) -> bool {
    result == (name@ == expected_name@ && !deleting && match (upgrade, expected_upgrade) {
        (Some(observed), Some(expected)) => observed@ == expected@,
        (None, None) => true,
        _ => false,
    })
}

pub open spec fn lifecycle_volume_scope_rule(
    namespace: Option<&str>, expected_namespace: &str,
    deployment: Option<&str>, expected_deployment: &str,
    deleting: bool, subject: Option<&str>, expected_subject: &str, result: bool,
) -> bool {
    result == (!deleting
        && (match namespace { Some(value) => value@ == expected_namespace@, None => false })
        && (match deployment { Some(value) => value@ == expected_deployment@, None => false })
        && (match subject { Some(value) => value@ == expected_subject@, None => false }))
}

pub open spec fn lifecycle_catalog_has_resource(observed: Seq<&str>, name: &str) -> bool {
    exists|index: int| 0 <= index < observed.len() && (#[trigger] observed[index])@ == name@
}

pub open spec fn lifecycle_catalog_has_prefix(
    observed: Seq<&str>, required: Seq<&str>, end: int,
) -> bool {
    forall|i: int| 0 <= i < end
        ==> lifecycle_catalog_has_resource(observed, #[trigger] required[i])
}

pub open spec fn lifecycle_required_resources_rule(
    observed: Seq<&str>, required: Seq<&str>, result: bool,
) -> bool {
    result <==> lifecycle_catalog_has_prefix(observed, required, required.len() as int)
}

pub open spec fn lifecycle_annotations_prefix(
    observations: Seq<(&str, Option<&str>, &str)>, spec_key: &str, end: int,
) -> bool {
    forall|i: int| 0 <= i < end ==> {
        let observation = #[trigger] observations[i];
        observation.0@ == spec_key@ || match observation.1 {
            Some(observed) => observed@ == observation.2@,
            None => false,
        }
    }
}

pub open spec fn lifecycle_annotations_rule(
    observations: Seq<(&str, Option<&str>, &str)>, spec_key: &str, result: bool,
) -> bool {
    result <==> lifecycle_annotations_prefix(observations, spec_key, observations.len() as int)
}

pub open spec fn allocation_sandbox_key_rule(
    observed: Option<&str>, expected: &str, result: bool,
) -> bool {
    result <==> observed.is_some() && observed.unwrap()@.len() > 0
        && observed.unwrap()@ == expected@
}

pub open spec fn sandbox_resource_size_rule(quantity: Option<u64>, result: bool) -> bool {
    result <==> quantity.is_some() && 1 <= quantity.unwrap() && quantity.unwrap() <= 1_048_576
}

pub open spec fn sandbox_provider_request_rule(
    owner: Option<&str>, deployment: &str, command: usize, timeout: bool,
    control_token: bool, result: bool,
) -> bool {
    result <==> owner.is_some() && owner.unwrap()@ == deployment@ && command != 0
        && !timeout && !control_token
}

pub open spec fn sandbox_deployment_rule(
    namespace: bool, deployment: bool, service_account: bool,
    runtime_class: Option<bool>, pull_secrets: bool, control_key_bytes: usize,
    result: bool,
) -> bool {
    result <==> namespace && deployment && service_account
        && (runtime_class.is_none() || runtime_class == Some(true))
        && pull_secrets && 32 <= control_key_bytes <= 8192
}

pub open spec fn sandbox_handle_identity_rule(name: bool, uid: bool, result: bool) -> bool {
    result <==> name && uid
}

pub open spec fn sandbox_client_authority_rule(
    pools: bool, capacity: bool, configuration: bool, scope: bool, startup: bool, result: bool,
) -> bool {
    result <==> pools && capacity && configuration && scope && startup
}

pub open spec fn sandbox_owned_metadata_rule(
    namespace: Option<&str>, expected_namespace: &str, owner: Option<&str>,
    deployment: &str, uid: Option<&str>, version: Option<&str>, result: bool,
) -> bool {
    result <==> namespace.is_some() && namespace.unwrap()@ == expected_namespace@
        && owner.is_some() && owner.unwrap()@ == deployment@
        && uid.is_some() && uid.unwrap()@.len() > 0
        && version.is_some() && version.unwrap()@.len() > 0
}

pub open spec fn sandbox_suspended_prefetch_rule(
    uid: Option<&str>, expected: &str, mode: Option<&str>, owned: bool, result: bool,
) -> bool {
    result <==> uid.is_some() && uid.unwrap()@ == expected@
        && mode.is_some() && mode.unwrap()@ == "Suspended"@ && owned
}

pub open spec fn sandbox_inventory_count_rule(count: usize, result: bool) -> bool {
    result <==> count <= 10_000
}

pub open spec fn sandbox_ready_for_binding_rule(
    deleting: bool, resumed: bool, ready: Option<bool>, result: bool,
) -> bool {
    result <==> !deleting && (resumed || (ready.is_some() && ready.unwrap()))
}

}
