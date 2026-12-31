//! Operator resource refusal and visibility rules.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("admin_permission_rules_spec.rs");

use crate::admin_money_failure_rules::{AdminCoreFailure, MoneyProblem};

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CollectionFailure {
    AdmissionPaused,
    AdmissionWritesUnavailable,
    NotAnOperator,
    InvalidRequest,
    Conflict,
    WarmPoolAmbiguous,
    NotFound,
    Unavailable,
    IdempotencyKeyReused,
    Gone,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures collection_core_rule(reason, result)))]
pub fn collection_core<D>(reason: AdminCoreFailure<D>) -> CollectionFailure {
    use CollectionFailure::*;
    match reason {
        AdminCoreFailure::AdmissionPaused => AdmissionPaused,
        AdminCoreFailure::AdmissionControlWritesUnavailable => AdmissionWritesUnavailable,
        AdminCoreFailure::Forbidden => NotAnOperator,
        AdminCoreFailure::InvalidRequest(_)
        | AdminCoreFailure::InvalidPressurePolicy
        | AdminCoreFailure::ServiceNotGranted => InvalidRequest,
        AdminCoreFailure::InvalidState => Conflict,
        _ => Unavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperatorFailure {
    Forbidden,
    NotFound,
    InvalidRequest,
    InvalidState,
    ProtectedProfile,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures collection_operator_rule(reason, result)))]
pub fn collection_operator(reason: OperatorFailure) -> CollectionFailure {
    match reason {
        OperatorFailure::Forbidden => CollectionFailure::NotAnOperator,
        OperatorFailure::NotFound => CollectionFailure::NotFound,
        OperatorFailure::InvalidRequest => CollectionFailure::InvalidRequest,
        OperatorFailure::InvalidState | OperatorFailure::ProtectedProfile => {
            CollectionFailure::Conflict
        }
        OperatorFailure::Unavailable => CollectionFailure::Unavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CollectionReply {
    NotAnOperator,
    AdmissionPaused,
    AdmissionWritesUnavailable,
    Problem(MoneyProblem),
}

/// Exact public operator statuses and recovery guidance (RFC 9110 §15).
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures collection_response_rule(reason, result)))]
pub fn collection_response(reason: CollectionFailure) -> CollectionReply {
    use CollectionFailure as Failure;
    use CollectionReply::*;
    match reason {
        Failure::NotAnOperator => NotAnOperator,
        Failure::AdmissionPaused => AdmissionPaused,
        Failure::AdmissionWritesUnavailable => AdmissionWritesUnavailable,
        Failure::InvalidRequest => Problem((
            400,
            "invalid-admin-request",
            "The operator request parameters are not valid.",
            "invalid_admin_request",
        )),
        Failure::WarmPoolAmbiguous => Problem((
            409,
            "warm-pool-ambiguous",
            "Disable the conflicting legacy pool before selecting a default.",
            "warm_pool_ambiguous",
        )),
        Failure::Conflict => Problem((
            409,
            "operator-conflict",
            "The operator action conflicts with current resource state.",
            "operator_conflict",
        )),
        Failure::NotFound => Problem((
            404,
            "operator-resource-not-found",
            "No operator resource matches this request.",
            "operator_resource_not_found",
        )),
        Failure::Unavailable => Problem((
            503,
            "operator-service-unavailable",
            "An operator dependency could not complete this request.",
            "operator_service_unavailable",
        )),
        Failure::IdempotencyKeyReused => Problem((
            422,
            "idempotency-key-reused",
            "This Idempotency-Key was already used with a different request.",
            "idempotency_key_reused",
        )),
        Failure::Gone => Problem((
            410,
            "warm-pool-gone",
            "This warm pool was retired and accepts no further changes.",
            "warm_pool_gone",
        )),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProtectedResourceKind {
    Sandbox,
    Profile,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProtectedFailure {
    Hidden(ProtectedResourceKind),
    InvalidRequest,
    Conflict,
    ProtectedProfile,
    Unavailable,
}

/// Forbidden and unknown resources share the hidden response of the requested kind.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures protected_operator_rule(reason, kind, result)))]
pub fn protected_operator(
    reason: OperatorFailure,
    kind: ProtectedResourceKind,
) -> ProtectedFailure {
    match reason {
        OperatorFailure::Forbidden | OperatorFailure::NotFound => ProtectedFailure::Hidden(kind),
        OperatorFailure::InvalidRequest => ProtectedFailure::InvalidRequest,
        OperatorFailure::InvalidState => ProtectedFailure::Conflict,
        OperatorFailure::ProtectedProfile => ProtectedFailure::ProtectedProfile,
        OperatorFailure::Unavailable => ProtectedFailure::Unavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures protected_response_rule(reason, result)))]
pub fn protected_response(reason: ProtectedFailure) -> MoneyProblem {
    use ProtectedFailure::*;
    match reason {
        Hidden(ProtectedResourceKind::Sandbox) => (
            404,
            "sandbox-not-found",
            "No sandbox matches this request.",
            "sandbox_not_found",
        ),
        Hidden(ProtectedResourceKind::Profile) => (
            404,
            "profile-not-found",
            "No profile matches this request.",
            "profile_not_found",
        ),
        InvalidRequest => (
            400,
            "invalid-admin-request",
            "The operator request parameters are not valid.",
            "invalid_admin_request",
        ),
        Conflict => (
            409,
            "operator-conflict",
            "The operator action conflicts with current resource state.",
            "operator_conflict",
        ),
        ProtectedProfile => (
            409,
            "profile-protected",
            "Deployment-owned profiles cannot be retired.",
            "profile_protected",
        ),
        Unavailable => (
            503,
            "operator-service-unavailable",
            "An operator dependency could not complete this request.",
            "operator_service_unavailable",
        ),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WarmPoolFailure {
    Forbidden,
    Invalid,
    Conflict,
    Ambiguous,
    NotFound,
    Unavailable,
    ProviderConfigurationDrift,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures warm_pool_failure_rule(reason, result)))]
pub fn warm_pool_failure(reason: WarmPoolFailure) -> CollectionFailure {
    match reason {
        WarmPoolFailure::Forbidden => CollectionFailure::NotAnOperator,
        WarmPoolFailure::Invalid => CollectionFailure::InvalidRequest,
        WarmPoolFailure::Conflict => CollectionFailure::Conflict,
        WarmPoolFailure::Ambiguous => CollectionFailure::WarmPoolAmbiguous,
        WarmPoolFailure::NotFound => CollectionFailure::NotFound,
        WarmPoolFailure::Unavailable | WarmPoolFailure::ProviderConfigurationDrift => {
            CollectionFailure::Unavailable
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WarmPoolWriteFailure {
    Pool(WarmPoolFailure),
    IdempotencyKeyReused,
    Gone,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures warm_pool_write_rule(reason, result)))]
pub fn warm_pool_write(reason: WarmPoolWriteFailure) -> CollectionFailure {
    match reason {
        WarmPoolWriteFailure::Pool(reason) => warm_pool_failure(reason),
        WarmPoolWriteFailure::IdempotencyKeyReused => CollectionFailure::IdempotencyKeyReused,
        WarmPoolWriteFailure::Gone => CollectionFailure::Gone,
    }
}

/// Select the exact settings path, a descendant separated by slash, or the
/// single gateway projection path. No look-alike prefix is admitted.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures switch_route_path_rule(path@, settings@, projection@, result)))]
pub fn switch_route_path(path: &[u8], settings: &[u8], projection: &[u8]) -> bool {
    if crate::entity_tag_equal(path, projection) {
        return true;
    }
    if path.len() < settings.len() || !crate::entity_tag_equal(&path[..settings.len()], settings) {
        return false;
    }
    path.len() == settings.len() || path[settings.len()] == b'/'
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MigrationFailure {
    Forbidden,
    NotFound,
    NotAdmitted,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MigrationReply {
    Forbidden,
    SandboxNotFound,
    Conflict(&'static str),
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures migration_problem_rule(reason, result)))]
pub fn migration_problem(reason: MigrationFailure) -> MigrationReply {
    match reason {
        MigrationFailure::Forbidden => MigrationReply::Forbidden,
        MigrationFailure::NotFound => MigrationReply::SandboxNotFound,
        MigrationFailure::NotAdmitted => MigrationReply::Conflict("runtime_migration_not_admitted"),
        MigrationFailure::Unavailable => MigrationReply::Unavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SwitchFailure<I> {
    Unauthenticated,
    Oversize,
    Missing(I),
    Forbidden,
    InvalidChange,
    WritesDisabled,
    Uninitialized,
    Malformed,
    Unavailable,
    VersionConflict,
    OperationConflict,
    Unknown(I),
}

/// Preserve status, code, static detail if applicable, and the original operation identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures switch_failure_rule(reason, result)))]
pub fn switch_failure<I>(
    reason: SwitchFailure<I>,
) -> (u16, &'static str, Option<&'static str>, Option<I>) {
    use SwitchFailure::*;
    match reason {
        Unauthenticated => (
            401,
            "runtime_switch_auth_required",
            Some("Gateway service authentication is required."),
            None,
        ),
        Oversize => (
            413,
            "runtime_switch_request_too_large",
            Some("The request exceeds 4096 bytes."),
            None,
        ),
        Missing(id) => (
            404,
            "runtime_switch_receipt_unconfirmed",
            Some("No confirmed receipt is visible for this operation."),
            Some(id),
        ),
        Forbidden => (403, "runtime_switch_forbidden", None, None),
        InvalidChange => (422, "runtime_switch_invalid_change", None, None),
        WritesDisabled => (503, "runtime_switch_writes_disabled", None, None),
        Uninitialized => (503, "runtime_switch_uninitialized", None, None),
        Malformed => (503, "runtime_switch_incompatible", None, None),
        Unavailable => (503, "runtime_switch_unavailable", None, None),
        VersionConflict => (409, "runtime_switch_version_conflict", None, None),
        OperationConflict => (409, "runtime_switch_operation_conflict", None, None),
        Unknown(id) => (503, "runtime_switch_outcome_unknown", None, Some(id)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum BindingFailure {
    Forbidden,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum BindingObservation<T> {
    Completed(T),
    Forbidden,
    Unavailable,
}

/// Only a completed bounded observation yields bytes. A forbidden source is distinct from timeout.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_observation_rule(observation, result)))]
pub fn binding_observation<T, D>(
    observation: Result<Result<T, BindingFailure>, D>,
) -> BindingObservation<T> {
    match observation {
        Ok(Ok(value)) => BindingObservation::Completed(value),
        Ok(Err(BindingFailure::Forbidden)) => BindingObservation::Forbidden,
        _ => BindingObservation::Unavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_size_rule(length, result)))]
pub fn binding_size_allowed(length: usize) -> bool {
    length <= 512 * 1024
}

/// A published binding name may contain at most 200 UTF-8 bytes and no Unicode
/// control scalar: https://doc.rust-lang.org/std/primitive.char.html#method.is_control.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_name_rule(name, result)))]
pub fn binding_name_allowed(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.len() > 200 {
        return false;
    }
    let mut chars = name.chars();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant bytes@ == name.spec_bytes(), bytes.len() <= 200,
            inspected_binding_name(name@, vstd::std_specs::iter::IteratorSpec::remaining(&chars)),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&chars).len()
    ))]
    loop {
        let Some(character) = chars.next() else {
            return true;
        };
        let scalar = character as u32;
        if scalar <= 31 || (127 <= scalar && scalar <= 159) {
            return false;
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum OperatorObservationSource<S> {
    Available(S),
    Unavailable,
}

/// Select the original configured observation source, or its explicit absence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operator_observation_source_rule(service,result)))]
pub fn operator_observation_source<S>(service: Option<S>) -> OperatorObservationSource<S> {
    match service {
        Some(service) => OperatorObservationSource::Available(service),
        None => OperatorObservationSource::Unavailable,
    }
}
