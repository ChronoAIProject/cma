//! Raw provider identity and fixed native lifecycle routing.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreateAuthority<'a> {
    Journaled(&'a str),
    Ordinary(Option<&'a str>),
    Missing,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_create_rule(journaled, key, result)))]
pub fn lifecycle_create_authority(journaled: bool, key: Option<&str>) -> CreateAuthority<'_> {
    match (journaled, key) {
        (true, Some(key)) => CreateAuthority::Journaled(key),
        (true, None) => CreateAuthority::Missing,
        (false, key) => CreateAuthority::Ordinary(key),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_resource_rule(name, expected, result)))]
pub fn lifecycle_api_resource(name: &str, expected: &str) -> bool {
    name == expected
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_member_rule(observed, expected, result)))]
pub fn lifecycle_member_exists(observed: Option<&str>, expected: &str) -> bool {
    matches!(observed, Some(value) if value == expected)
}

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LifecycleIncarnation<'a> {
    pub scope: &'a str,
    pub namespace: &'a str,
    pub name: &'a str,
    pub uid: &'a str,
    pub generation: i64,
    pub identity_digest: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_incarnation_rule(observed, retained, result)))]
pub fn lifecycle_incarnation_matches(
    observed: LifecycleIncarnation<'_>,
    retained: LifecycleIncarnation<'_>,
) -> bool {
    observed.scope == retained.scope
        && observed.namespace == retained.namespace
        && observed.name == retained.name
        && observed.uid == retained.uid
        && observed.generation == retained.generation
        && observed.identity_digest == retained.identity_digest
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_annotation_rule(key, spec_key, observed, expected, result)))]
pub fn lifecycle_annotation_matches(
    key: &str,
    spec_key: &str,
    observed: Option<&str>,
    expected: &str,
) -> bool {
    key == spec_key || lifecycle_member_exists(observed, expected)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LifecycleCreatePlan<T> {
    Reuse(T),
    Post,
    ExistingRefusal,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_named_create_rule(observed, receipted, result)))]
pub fn lifecycle_named_create<T>(observed: Option<T>, receipted: bool) -> LifecycleCreatePlan<T> {
    match observed {
        Some(_) if receipted => LifecycleCreatePlan::ExistingRefusal,
        Some(object) => LifecycleCreatePlan::Reuse(object),
        None => LifecycleCreatePlan::Post,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LifecyclePostResult<T, E> {
    Applied(T),
    ReadOriginal(E),
    Failed(E),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_create_response_rule(replied, receipted, result)))]
pub fn lifecycle_create_response<T, E>(
    replied: Result<T, E>,
    receipted: bool,
) -> LifecyclePostResult<T, E> {
    match replied {
        Ok(object) => LifecyclePostResult::Applied(object),
        Err(error) if receipted => LifecyclePostResult::Failed(error),
        Err(error) => LifecyclePostResult::ReadOriginal(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_mode_rule(suspended, result)))]
pub fn lifecycle_mode(suspended: bool) -> &'static str {
    if suspended {
        "Suspended"
    } else {
        "Running"
    }
}

// Kubernetes API Status reason NotFound is HTTP 404.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_missing_delete_rule(code, result)))]
pub fn lifecycle_missing_delete(code: u16) -> bool {
    code == 404
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_metadata_rule(name, expected_name, deleting, upgrade, expected_upgrade, result)))]
pub fn admitted_metadata_matches(
    name: &str,
    expected_name: &str,
    deleting: bool,
    upgrade: Option<&str>,
    expected_upgrade: Option<&str>,
) -> bool {
    let same_upgrade = match (upgrade, expected_upgrade) {
        (Some(observed), Some(expected)) => observed == expected,
        (None, None) => true,
        _ => false,
    };
    same_upgrade && name == expected_name && !deleting
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_volume_scope_rule(namespace, expected_namespace, deployment, expected_deployment, deleting, subject, expected_subject, result)))]
pub fn legacy_volume_scope_matches(
    namespace: Option<&str>,
    expected_namespace: &str,
    deployment: Option<&str>,
    expected_deployment: &str,
    deleting: bool,
    subject: Option<&str>,
    expected_subject: &str,
) -> bool {
    lifecycle_member_exists(namespace, expected_namespace)
        && lifecycle_member_exists(deployment, expected_deployment)
        && !deleting
        && lifecycle_member_exists(subject, expected_subject)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_required_resources_rule(observed@, required@, result)))]
pub fn lifecycle_required_resources_present(observed: &[&str], required: &[&str]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= required.len(),
            lifecycle_catalog_has_prefix(observed@, required@, index as int),
        decreases required.len() - index,
    ))]
    while index < required.len() {
        let name = required[index];
        let mut position = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant position <= observed.len(),
                forall|i: int| 0 <= i < position ==> (#[trigger] observed@[i])@ != name@,
            decreases observed.len() - position,
        ))]
        while position < observed.len() && !lifecycle_api_resource(observed[position], name) {
            position += 1;
        }
        if position == observed.len() {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_annotations_rule(observations@, spec_key, result)))]
pub fn lifecycle_annotations_match(
    observations: &[(&str, Option<&str>, &str)],
    spec_key: &str,
) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= observations.len(),
            lifecycle_annotations_prefix(observations@, spec_key, index as int),
        decreases observations.len() - index,
    ))]
    while index < observations.len() {
        let (key, observed, expected) = observations[index];
        if !lifecycle_annotation_matches(key, spec_key, observed, expected) {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures allocation_sandbox_key_rule(observed, expected, result)))]
pub fn allocation_sandbox_key_matches(observed: Option<&str>, expected: &str) -> bool {
    matches!(observed, Some(observed) if !observed.is_empty() && observed == expected)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_resource_size_rule(quantity, result)))]
pub fn sandbox_resource_size_allowed(quantity: Option<u64>) -> bool {
    matches!(quantity, Some(quantity) if 1 <= quantity && quantity <= 1_048_576)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_provider_request_rule(owner, deployment, command, timeout, control_token, result)))]
pub fn sandbox_provider_request_allowed(
    owner: Option<&str>,
    deployment: &str,
    command: usize,
    timeout: bool,
    control_token: bool,
) -> bool {
    owner == Some(deployment) && command != 0 && !timeout && !control_token
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_deployment_rule(namespace, deployment, service_account, runtime_class, pull_secrets, control_key_bytes, result)))]
pub fn sandbox_deployment_allowed(
    namespace: bool,
    deployment: bool,
    service_account: bool,
    runtime_class: Option<bool>,
    pull_secrets: bool,
    control_key_bytes: usize,
) -> bool {
    namespace
        && deployment
        && service_account
        && match runtime_class {
            Some(valid) => valid,
            None => true,
        }
        && pull_secrets
        && 32 <= control_key_bytes
        && control_key_bytes <= 8192
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_handle_identity_rule(name, uid, result)))]
pub fn sandbox_handle_identity_allowed(name: bool, uid: bool) -> bool {
    name && uid
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_client_authority_rule(pools, capacity, configuration, scope, startup, result)))]
pub fn sandbox_client_authority(
    pools: bool, capacity: bool, configuration: bool, scope: bool, startup: bool,
) -> bool {
    pools && capacity && configuration && scope && startup
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_owned_metadata_rule(namespace, expected_namespace, owner, deployment, uid, version, result)))]
pub fn sandbox_owned_metadata(
    namespace: Option<&str>,
    expected_namespace: &str,
    owner: Option<&str>,
    deployment: &str,
    uid: Option<&str>,
    version: Option<&str>,
) -> bool {
    namespace == Some(expected_namespace)
        && owner == Some(deployment)
        && matches!(uid, Some(uid) if !uid.is_empty())
        && matches!(version, Some(version) if !version.is_empty())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_suspended_prefetch_rule(uid, expected, mode, owned, result)))]
pub fn sandbox_suspended_prefetch(
    uid: Option<&str>, expected: &str, mode: Option<&str>, owned: bool,
) -> bool {
    uid == Some(expected) && mode == Some("Suspended") && owned
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_inventory_count_rule(count, result)))]
pub fn sandbox_inventory_count_allowed(count: usize) -> bool {
    count <= 10_000
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_ready_for_binding_rule(deleting, resumed, ready, result)))]
pub fn sandbox_ready_for_binding(deleting: bool, resumed: bool, ready: Option<bool>) -> bool {
    !deleting && (resumed || ready == Some(true))
}
