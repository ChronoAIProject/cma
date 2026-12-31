//! Failures shared by retained core foundations.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("error_spec.rs");
use crate::InvalidPressurePolicy;

/// A protocol-independent core refusal or dependency failure.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum CoreError {
    #[cfg_attr(
        not(verus_keep_ghost),
        error("saving admission ceilings is not available yet")
    )]
    AdmissionCeilingsWritesUnavailable,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("new work is temporarily paused; existing work continues")
    )]
    AdmissionPaused,
    #[cfg_attr(not(verus_keep_ghost), error("admission capacity is unavailable: {0}"))]
    AdmissionCapacity(crate::admission::CapacityKind),
    /// The compatible-reader rollout has not enabled admission control writes.
    #[cfg_attr(
        not(verus_keep_ghost),
        error("saving admission control is not available yet")
    )]
    AdmissionControlWritesUnavailable,
    /// The compatible-reader rollout has not enabled model budget settings writes.
    #[cfg_attr(
        not(verus_keep_ghost),
        error("saving model budget settings is not available yet")
    )]
    ModelBudgetWritesUnavailable,
    /// The caller lacks the required authority.
    #[cfg_attr(not(verus_keep_ghost), error("forbidden"))]
    Forbidden,
    /// A well-formed request contains an unusable value.
    #[cfg_attr(not(verus_keep_ghost), error("invalid request: {0}"))]
    InvalidRequest(String),
    /// The operation cannot run in the resource's current state.
    #[cfg_attr(not(verus_keep_ghost), error("invalid state for operation: {0}"))]
    InvalidState(String),
    /// A runtime dependency could not be reached.
    #[cfg_attr(not(verus_keep_ghost), error("runtime unavailable: {0}"))]
    RuntimeUnavailable(String),
    /// A runtime answered but refused the operation.
    #[cfg_attr(not(verus_keep_ghost), error("runtime refused: {0}"))]
    RuntimeRefused(String),
    /// A service required by the request was not granted.
    #[cfg_attr(not(verus_keep_ghost), error("service not granted: {0}"))]
    ServiceNotGranted(String),
    /// The identity service catalogue could not be read.
    #[cfg_attr(not(verus_keep_ghost), error("service catalogue unavailable: {0}"))]
    ServiceCatalogUnavailable(String),
    /// The skill catalogue could not be read completely.
    #[cfg_attr(not(verus_keep_ghost), error("skill catalogue unavailable: {0}"))]
    SkillCatalogUnavailable(String),
    /// A pressure policy violates its hysteresis contract.
    #[cfg_attr(not(verus_keep_ghost), error("invalid pressure policy: {0}"))]
    InvalidPressurePolicy(#[cfg_attr(not(verus_keep_ghost), from)] InvalidPressurePolicy),
}

impl CoreError {
    /// Stable machine-readable code for public-interface projections.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures error_code(self, r)))]
    pub fn code(&self) -> &'static str {
        match self {
            Self::AdmissionPaused => "admission_paused",
            Self::AdmissionCapacity(kind) => kind.code(),
            Self::AdmissionCeilingsWritesUnavailable => "admission_ceilings_writes_unavailable",
            Self::AdmissionControlWritesUnavailable => "admission_control_writes_unavailable",
            Self::ModelBudgetWritesUnavailable => "model_budget_writes_unavailable",
            Self::Forbidden => "forbidden",
            Self::InvalidRequest(_) => "invalid_request",
            Self::InvalidState(_) => "invalid_state",
            Self::RuntimeUnavailable(_) => "runtime_unavailable",
            Self::RuntimeRefused(_) => "runtime_refused",
            Self::ServiceNotGranted(_) => "service_not_granted",
            Self::ServiceCatalogUnavailable(_) => "service_catalogue_unavailable",
            Self::SkillCatalogUnavailable(_) => "skill_catalogue_unavailable",
            Self::InvalidPressurePolicy(_) => "invalid_pressure_policy",
        }
    }
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl std::fmt::Display for CoreError { fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { loop {} } }
#[cfg(verus_keep_ghost)]
impl std::error::Error for CoreError {}
#[cfg(verus_keep_ghost)]
impl From<InvalidPressurePolicy> for CoreError { fn from(_: InvalidPressurePolicy) -> Self { loop {} } }
