//! Identity and retirement rules for updating an existing pool.

use crate::home_export_job_shape::HomeClaimMode;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("management_target_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const CLAIM_OP_ID_ANNOTATION: &str = "cma/op-id";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const CLAIM_OP_FENCE_ANNOTATION: &str = "cma/op-fence";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const CLAIM_KEY_ANNOTATION: &str = "cma/pool-claim-key";

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct NativeClaimFence<'a> {
    pub op_id: &'a str,
    pub op_fence: u64,
    pub claim_key: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct NativeClaimFenceAnnotations<'a> {
    pub op_id: (&'static str, &'a str),
    pub op_fence: (&'static str, u64),
    pub claim_key: (&'static str, &'a str),
}

// Bind all three annotation keys to the original fenced Claim values.
#[cfg_attr(verus_keep_ghost, verus_spec(annotations => ensures native_claim_fence_annotations_rule(fence, annotations)))]
pub fn native_claim_fence_annotations(
    fence: Option<NativeClaimFence<'_>>,
) -> Option<NativeClaimFenceAnnotations<'_>> {
    match fence {
        Some(fence) => Some(NativeClaimFenceAnnotations {
            op_id: (CLAIM_OP_ID_ANNOTATION, fence.op_id),
            op_fence: (CLAIM_OP_FENCE_ANNOTATION, fence.op_fence),
            claim_key: (CLAIM_KEY_ANNOTATION, fence.claim_key),
        }),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const POOL_OP_FENCE_ANNOTATION: &str = "cma/pool-op-fence";

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_definition_fence_rule(fence, result)))]
pub fn pool_definition_fence(fence: Option<u64>) -> Option<(&'static str, u64)> {
    match fence {
        Some(fence) => Some((POOL_OP_FENCE_ANNOTATION, fence)),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_sandbox_selector_template_rule(policy, template_name, result)))]
pub fn pool_sandbox_selector_template<'a, P>(
    policy: Option<&P>,
    template_name: &'a str,
) -> Option<&'a str> {
    match policy {
        Some(_) => Some(template_name),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PoolTemplateNetwork<'a, P> {
    Static(Option<&'a P>),
    Managed(&'a P),
    Default,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_template_network_rule(static_mode, policy, result)))]
pub fn pool_template_network<P>(
    static_mode: bool,
    policy: Option<&P>,
) -> PoolTemplateNetwork<'_, P> {
    match (static_mode, policy) {
        (true, policy) => PoolTemplateNetwork::Static(policy),
        (false, Some(policy)) => PoolTemplateNetwork::Managed(policy),
        (false, None) => PoolTemplateNetwork::Default,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct NativeTemplateHome {
    pub mount_path: &'static str,
    pub initializer: Option<NativeTemplateInitializer>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct NativeTemplateInitializer {
    pub layout: &'static str,
    pub command: &'static str,
    pub cpu_millis: u32,
    pub memory_mib: u32,
}

// Pick the runtime mount and initializer together from the original persisted Home mode.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_template_home_rule(mode, cpu_millis, memory_mib, result)))]
pub fn native_template_home(
    mode: HomeClaimMode,
    cpu_millis: u32,
    memory_mib: u32,
) -> NativeTemplateHome {
    let (mount_path, layout, command) = match mode {
        HomeClaimMode::LegacySnapshot => {
            return NativeTemplateHome {
                mount_path: "/home/cma",
                initializer: None,
            };
        }
        HomeClaimMode::NativeVctEmpty => ("/home/cma", "native-vct-empty-v1", "--initialize-home"),
        HomeClaimMode::NativeVctFullHome => ("/home", "native-vct-full-home-v2", "--initialize-home-tree"),
    };
    NativeTemplateHome {
        mount_path,
        initializer: Some(NativeTemplateInitializer {
            layout,
            command,
            cpu_millis: if cpu_millis < 100 { 100 } else { cpu_millis },
            memory_mib: if memory_mib < 64 { 64 } else { memory_mib },
        }),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_admission_open_rule(retiring, cold_retiring, result)))]
pub fn pool_admission_is_open(retiring: bool, cold_retiring: bool) -> bool {
    !retiring && !cold_retiring
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_target_admission_rule(replicas, markers, result)))]
pub fn pool_target_admission_allowed(replicas: u32, markers: (bool, bool)) -> bool {
    replicas == 0 || pool_admission_is_open(markers.0, markers.1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_target_uid_rule(original, observed, result)))]
pub fn pool_target_uid_matches(original: Option<&str>, observed: Option<&str>) -> bool {
    match (original, observed) {
        (Some(original), Some(observed)) => original == observed,
        (None, None) => true,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_target_recovery_rule(original, observed, verified, result)))]
pub fn pool_target_recovery_matches(
    original: Option<&str>,
    observed: Option<&str>,
    verified: Option<bool>,
) -> bool {
    pool_target_uid_matches(original, observed) && matches!(verified, Some(true))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_target_needs_patch_rule(original, desired, result)))]
pub fn pool_target_needs_patch(original: u32, desired: u32) -> bool {
    original != desired
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_resize_check_seed_rule(replicas, resources_present, configuration_drift, result)))]
pub fn pool_resize_checks_seed(
    replicas: u32,
    resources_present: bool,
    configuration_drift: bool,
) -> bool {
    replicas > 0 && (resources_present || configuration_drift)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_seed_identity_rule(expected_uid, uid, deleting, format, ready, result)))]
pub fn pool_seed_matches(
    expected_uid: &str,
    uid: Option<&str>,
    deleting: bool,
    format: Option<&str>,
    ready: Option<bool>,
) -> bool {
    let uid_matches = matches!(uid, Some(uid) if uid == expected_uid);
    let format_matches = matches!(format, Some(format) if format == "1");
    uid_matches && !deleting && format_matches && matches!(ready, Some(true))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub enum PoolReconcileCreate<T> {
    Acknowledged(T),
    Recovered(T),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_reconcile_create_reply_rule(reply, result)))]
pub fn pool_reconcile_create_reply<T, E>(reply: Result<T, E>) -> Result<PoolReconcileCreate<T>, E> {
    match reply {
        Ok(actual) => Ok(PoolReconcileCreate::Acknowledged(actual)),
        Err(error) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_create_readback_rule(create_error, observed, result)))]
pub fn pool_create_readback<T, E>(create_error: E, observed: Result<Option<T>, E>) -> Result<T, E> {
    match observed {
        Ok(Some(actual)) => Ok(actual),
        Ok(None) => Err(create_error),
        Err(read_error) => Err(read_error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub enum BoundPoolSpecError<E> {
    Verification(E),
    Retiring,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bound_pool_spec_result_rule(specs, retiring, cold_retiring, result)))]
pub fn bound_pool_spec_result<E>(
    specs: Result<(), E>,
    retiring: bool,
    cold_retiring: bool,
) -> Result<(), BoundPoolSpecError<E>> {
    match specs {
        Ok(()) => Ok(()),
        Err(error) if pool_admission_is_open(retiring, cold_retiring) => {
            Err(BoundPoolSpecError::Verification(error))
        }
        Err(_) => Err(BoundPoolSpecError::Retiring),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bound_pool_read_order_rule(template, pool, result)))]
pub fn bound_pool_read_result<T, P, E>(
    template: Result<Option<T>, E>,
    pool: Result<Option<P>, E>,
) -> Result<(Option<T>, Option<P>), E> {
    match (template, pool) {
        (Err(error), _) | (Ok(_), Err(error)) => Err(error),
        (Ok(template), Ok(pool)) => Ok((template, pool)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bound_surviving_pool_rule(template_present, markers, result)))]
pub fn bound_surviving_pool_allowed(template_present: bool, markers: (bool, bool)) -> bool {
    template_present || pool_admission_is_open(markers.0, markers.1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bound_zero_live_pair_rule(pool, template, result)))]
pub fn bound_zero_live_pair<P, T>(
    pool: Option<(P, bool)>,
    template: Option<(T, bool)>,
) -> Option<(P, T)> {
    match (pool, template) {
        (Some((pool, false)), Some((template, false))) => Some((pool, template)),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct BoundPoolIdentity<'a> {
    pub pool_name: &'a str,
    pub pool_uid: &'a str,
    pub template_name: &'a str,
    pub template_uid: &'a str,
    pub config_digest: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bound_zero_status_rule(expected, actual, same_spec, same_policy, observed, desired, ready, result)))]
pub fn bound_zero_status(
    expected: BoundPoolIdentity<'_>,
    actual: BoundPoolIdentity<'_>,
    same_spec: bool,
    same_policy: bool,
    observed: bool,
    desired: u32,
    ready: u32,
) -> bool {
    expected.pool_name == actual.pool_name
        && expected.pool_uid == actual.pool_uid
        && expected.template_name == actual.template_name
        && expected.template_uid == actual.template_uid
        && expected.config_digest == actual.config_digest
        && same_spec
        && same_policy
        && observed
        && desired == 0
        && ready == 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FencedPoolTargetAction {
    Patch,
    Reread,
    Keep,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fenced_pool_target_rule(current, target, observed_fence, held_fence, can_reread, result)))]
pub fn fenced_pool_target_action(
    current: u32,
    target: u32,
    observed_fence: Option<u64>,
    held_fence: u64,
    can_reread: bool,
) -> FencedPoolTargetAction {
    match observed_fence {
        Some(fence) if current == target && fence <= held_fence => {
            if can_reread && fence != held_fence {
                FencedPoolTargetAction::Reread
            } else {
                FencedPoolTargetAction::Keep
            }
        }
        _ => FencedPoolTargetAction::Patch,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FencedPoolPatchErrorAction {
    Reread,
    PreconditionFailed,
    ProviderError,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fenced_pool_patch_error_rule(status, can_reread, result)))]
pub fn fenced_pool_patch_error_action(
    status: Option<u16>,
    can_reread: bool,
) -> FencedPoolPatchErrorAction {
    if can_reread && matches!(status, Some(404 | 409 | 412)) {
        FencedPoolPatchErrorAction::Reread
    } else if matches!(status, Some(412)) {
        FencedPoolPatchErrorAction::PreconditionFailed
    } else {
        FencedPoolPatchErrorAction::ProviderError
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ExpectedPoolRetirement<'a> {
    pub namespace: &'a str,
    pub owner: &'a str,
    pub uid: Option<&'a str>,
    pub kind: &'a str,
    pub config_digest: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ObservedPoolRetirement<'a> {
    pub namespace: Option<&'a str>,
    pub owner: Option<&'a str>,
    pub uid: Option<&'a str>,
    pub kind: Option<&'a str>,
    pub config_digest: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PoolRetirementIdentity {
    Foreign,
    Replaced,
    DefinitionMismatch,
    Original,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_retirement_identity_rule(expected, observed, result)))]
pub fn pool_retirement_identity(
    expected: ExpectedPoolRetirement<'_>,
    observed: ObservedPoolRetirement<'_>,
) -> PoolRetirementIdentity {
    if !matches!(observed.namespace, Some(namespace) if namespace == expected.namespace)
        || !matches!(observed.owner, Some(owner) if owner == expected.owner)
    {
        return PoolRetirementIdentity::Foreign;
    }
    if expected.uid.is_some() && !pool_target_uid_matches(expected.uid, observed.uid) {
        return PoolRetirementIdentity::Replaced;
    }
    if !matches!(observed.kind, Some(kind) if kind == expected.kind)
        || !matches!(observed.config_digest, Some(digest) if digest == expected.config_digest)
    {
        return PoolRetirementIdentity::DefinitionMismatch;
    }
    PoolRetirementIdentity::Original
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures named_pool_delete_write_rule(deletion, result)))]
pub fn named_pool_delete_requires_write<T>(deletion: Option<T>) -> bool {
    deletion.is_none()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub enum NamedPoolDeleteError<E> {
    PreconditionFailed,
    Failure(E),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures named_pool_delete_rule(reply, result)))]
pub fn named_pool_delete_result<E>(
    reply: Result<(), (Option<u16>, E)>,
) -> Result<bool, NamedPoolDeleteError<E>> {
    match reply {
        Ok(()) => Ok(true),
        Err((Some(404), _)) => Ok(false),
        Err((Some(412), _)) => Err(NamedPoolDeleteError::PreconditionFailed),
        Err((_, error)) => Err(NamedPoolDeleteError::Failure(error)),
    }
}

/// Removal state observed by the native provider.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PoolRemovalStatus {
    /// Wait for the named pool to disappear before removing its template.
    PendingPoolDeletion,
    /// Wait for the named template to disappear.
    PendingTemplateDeletion,
    /// Both original definitions are absent.
    Removed,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_removal_observation_rule(pool, template, result)))]
pub fn pool_removal_observation<P, T, E>(
    pool: Result<Option<P>, E>,
    template: Result<Option<T>, E>,
) -> Result<PoolRemovalStatus, E> {
    match pool {
        Err(error) => Err(error),
        Ok(Some(_)) => Ok(PoolRemovalStatus::PendingPoolDeletion),
        Ok(None) => match template {
            Err(error) => Err(error),
            Ok(Some(_)) => Ok(PoolRemovalStatus::PendingTemplateDeletion),
            Ok(None) => Ok(PoolRemovalStatus::Removed),
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub enum CachedPoolRetirement<'a> {
    Pending,
    Delete(&'a str),
    ReadLive,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cached_pool_retirement_rule(expected_uid, uid, deleting, result)))]
pub fn cached_pool_retirement<'a>(
    expected_uid: Option<&str>,
    uid: Option<&'a str>,
    deleting: bool,
) -> CachedPoolRetirement<'a> {
    if expected_uid.is_some() && !pool_target_uid_matches(expected_uid, uid) {
        return CachedPoolRetirement::ReadLive;
    }
    if deleting {
        return CachedPoolRetirement::Pending;
    }
    match uid {
        Some(uid) if !uid.is_empty() => CachedPoolRetirement::Delete(uid),
        _ => CachedPoolRetirement::ReadLive,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CachedPoolDelete {
    Pending,
    Absent,
    ReadLive,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cached_pool_delete_rule(reply, result)))]
pub fn cached_pool_delete_result<E>(
    reply: Result<(), (Option<u16>, E)>,
) -> Result<CachedPoolDelete, E> {
    match reply {
        Ok(()) => Ok(CachedPoolDelete::Pending),
        Err((Some(404), _)) => Ok(CachedPoolDelete::Absent),
        Err((Some(409 | 412), _)) => Ok(CachedPoolDelete::ReadLive),
        Err((_, error)) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_watch_absent_rule(synced, present, result)))]
pub fn pool_watch_absent(synced: bool, present: bool) -> bool {
    synced && !present
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_watch_removed_rule(present, expected_uid, removed_uid, result)))]
pub fn pool_watch_removed(
    present: bool,
    expected_uid: Option<&str>,
    removed_uid: Option<&str>,
) -> bool {
    !present && expected_uid.is_some() && pool_target_uid_matches(expected_uid, removed_uid)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_watch_deleting_rule(expected_uid, deleting_uid, result)))]
pub fn pool_watch_deleting(expected_uid: Option<&str>, deleting_uid: Option<&str>) -> bool {
    deleting_uid.is_some()
        && (expected_uid.is_none() || pool_target_uid_matches(expected_uid, deleting_uid))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_watch_requires_get_rule(absence, result)))]
pub fn pool_watch_requires_get(absence: Option<(bool, Option<bool>)>) -> bool {
    match absence {
        None | Some((true, Some(true))) => false,
        Some(_) => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_reconcile_fence_rule(op_id_bytes, fence, result)))]
pub fn pool_reconcile_fence_valid(op_id_bytes: usize, fence: u64) -> bool {
    op_id_bytes > 0 && op_id_bytes <= 128 && fence != 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PoolDefinitionObservation<T> {
    Cached(Option<T>),
    ReadLive,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_definition_observation_rule(cached, result)))]
pub fn pool_definition_observation<T>(
    cached: Option<Option<T>>,
) -> PoolDefinitionObservation<T> {
    match cached {
        Some(cached) => PoolDefinitionObservation::Cached(cached),
        None => PoolDefinitionObservation::ReadLive,
    }
}
