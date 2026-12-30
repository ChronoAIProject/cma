use crate::store::SandboxStoreError;
use cma_types::{admission::CapacityKind, CoreError};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("error_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum BindingError {
    #[cfg_attr(not(verus_keep_ghost), error("{0}"))]
    ResetRefused(&'static str),
    #[cfg_attr(
        not(verus_keep_ghost),
        error("new work is temporarily paused; existing work continues")
    )]
    AdmissionPaused,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("retained Sandbox capacity is temporarily unavailable")
    )]
    GlobalCapacityReached,
    #[cfg_attr(not(verus_keep_ghost), error("forbidden"))]
    Forbidden,
    #[cfg_attr(not(verus_keep_ghost), error("binding not found"))]
    NotFound,
    #[cfg_attr(not(verus_keep_ghost), error("invalid binding request: {0}"))]
    InvalidRequest(String),
    #[cfg_attr(not(verus_keep_ghost), error("binding changed or is not ready"))]
    Conflict,
    #[cfg_attr(not(verus_keep_ghost), error(
        "skill {id:?} is installed at version {installed:?}; changing it to version {requested:?} is unsupported for an existing binding"
    ))]
    SkillVersionUpdateUnsupported {
        id: String,
        installed: String,
        requested: String,
    },
    #[cfg_attr(not(verus_keep_ghost), error("This binding's sandbox or workspace is missing or removed. Reconnect the channel to an available agent."))]
    ResourcesUnavailable,
    #[cfg_attr(not(verus_keep_ghost), error("This binding update cannot preserve the existing Agent conversation and home. Service scope, skills, prompt, model, environment and conversation affinity remain pinned. To use a different service scope, create a new binding with the required scope. The binding and its retained work have not been changed. Rotate a credential with the current profile before changing metadata."))]
    ReconfigurationUnsupported,
    #[cfg_attr(not(verus_keep_ghost), error("binding dependency unavailable: {0}"))]
    Unavailable(String),
    #[cfg_attr(not(verus_keep_ghost), error("binding data is not usable: {0}"))]
    Corrupt(String),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_store_error_rule(error, result)))]
pub fn classify_binding_store_error(
    error: SandboxStoreError,
) -> Result<BindingError, SandboxStoreError> {
    match error {
        SandboxStoreError::AdmissionPaused => Ok(BindingError::AdmissionPaused),
        SandboxStoreError::GlobalCapacityReached => Ok(BindingError::GlobalCapacityReached),
        SandboxStoreError::NotFound => Ok(BindingError::NotFound),
        SandboxStoreError::Conflict | SandboxStoreError::Duplicate => Ok(BindingError::Conflict),
        SandboxStoreError::Corrupt(detail) => Ok(BindingError::Corrupt(detail)),
        other => Err(other),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_core_error_rule(error, result)))]
pub fn classify_binding_core_error(error: CoreError) -> Result<BindingError, CoreError> {
    match error {
        CoreError::AdmissionPaused => Ok(BindingError::AdmissionPaused),
        CoreError::AdmissionCapacity(CapacityKind::RetainedHomes) => {
            Ok(BindingError::GlobalCapacityReached)
        }
        CoreError::InvalidRequest(detail) => Ok(BindingError::InvalidRequest(detail)),
        CoreError::InvalidState(_) => Ok(BindingError::Conflict),
        other => Err(other),
    }
}
