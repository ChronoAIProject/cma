use cma_sandbox_domain::binding::error::BindingError;
use cma_sandbox_domain::store::SandboxStoreError;
use cma_types::{admission::CapacityKind, CoreError};

#[test]
fn binding_store_mapping_preserves_specific_refusals_and_fallback_text() {
    assert!(matches!(
        BindingError::from(SandboxStoreError::Duplicate),
        BindingError::Conflict
    ));
    assert!(matches!(
        BindingError::from(SandboxStoreError::NotFound),
        BindingError::NotFound
    ));
    assert_eq!(
        BindingError::from(SandboxStoreError::SequenceConflict).to_string(),
        "binding dependency unavailable: event sequence would not be gap-free"
    );
    assert_eq!(
        BindingError::from(SandboxStoreError::Corrupt("broken receipt".into())).to_string(),
        "binding data is not usable: broken receipt"
    );
}

#[test]
fn binding_core_mapping_preserves_capacity_kind_and_fallback_text() {
    assert!(matches!(
        BindingError::from(CoreError::AdmissionCapacity(CapacityKind::RetainedHomes)),
        BindingError::GlobalCapacityReached
    ));
    assert!(matches!(
        BindingError::from(CoreError::AdmissionCapacity(CapacityKind::ActiveSessions)),
        BindingError::Unavailable(_)
    ));
    assert_eq!(
        BindingError::from(CoreError::Forbidden).to_string(),
        "binding dependency unavailable: forbidden"
    );
    assert_eq!(
        BindingError::from(CoreError::InvalidRequest("bad arguments".into())).to_string(),
        "invalid binding request: bad arguments"
    );
}
