use crate::store::SandboxStoreError;
use cma_types::CoreError;

#[path = "error_routes.rs"]
mod error_routes;

pub use error_routes::{classify_binding_core_error, classify_binding_store_error, BindingError};

impl From<SandboxStoreError> for BindingError {
    // formal: blocked — thiserror Display renders the exact fallback from classify_binding_store_error.
    fn from(error: SandboxStoreError) -> Self {
        classify_binding_store_error(error)
            .unwrap_or_else(|fallback| Self::Unavailable(fallback.to_string()))
    }
}

impl From<CoreError> for BindingError {
    // formal: blocked — thiserror Display renders the exact fallback from classify_binding_core_error.
    fn from(error: CoreError) -> Self {
        classify_binding_core_error(error)
            .unwrap_or_else(|fallback| Self::Unavailable(fallback.to_string()))
    }
}

#[cfg(test)]
mod capacity_tests {
    use super::*;
    use cma_types::admission::CapacityKind;

    #[test]
    fn binding_store_capacity_refusal_preserves_its_domain_type() {
        assert!(matches!(
            BindingError::from(SandboxStoreError::GlobalCapacityReached),
            BindingError::GlobalCapacityReached,
        ));
        assert!(matches!(
            BindingError::from(SandboxStoreError::AdmissionPaused),
            BindingError::AdmissionPaused,
        ));
    }

    #[test]
    fn binding_custody_capacity_refusal_preserves_only_the_home_capacity_kind() {
        assert!(matches!(
            BindingError::from(CoreError::AdmissionCapacity(CapacityKind::RetainedHomes)),
            BindingError::GlobalCapacityReached,
        ));
        for kind in [CapacityKind::Registrations, CapacityKind::ActiveSessions] {
            assert!(matches!(
                BindingError::from(CoreError::AdmissionCapacity(kind)),
                BindingError::Unavailable(_),
            ));
        }
        assert_eq!(
            CoreError::AdmissionCapacity(CapacityKind::RetainedHomes).code(),
            "sandbox_capacity_unavailable",
        );
        assert!(matches!(
            BindingError::from(CoreError::AdmissionPaused),
            BindingError::AdmissionPaused,
        ));
    }
}
