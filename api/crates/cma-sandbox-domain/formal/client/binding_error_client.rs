use cma_sandbox_domain::binding::error::{
    classify_binding_core_error, classify_binding_store_error,
};
use cma_sandbox_domain::store::SandboxStoreError;
use cma_types::{admission::CapacityKind, CoreError};
use vstd::prelude::*;

verus! {

pub fn check_binding_store_error(input: SandboxStoreError) {
    let ghost duplicate = input is Duplicate;
    let classified = classify_binding_store_error(input);
    assert(duplicate ==> classified is Ok && classified->Ok_0 is Conflict); // checks binding_store_error_rule with binding_error_client::check_binding_store_error in binding_error::binding_store_mapping_preserves_specific_refusals_and_fallback_text
    let missing = classify_binding_store_error(SandboxStoreError::NotFound);
    let other = classify_binding_store_error(SandboxStoreError::SequenceConflict);
    assert(missing is Ok && missing->Ok_0 is NotFound);
    assert(other is Err && other->Err_0 is SequenceConflict);
}

pub fn check_binding_core_error(kind: CapacityKind) {
    let classified = classify_binding_core_error(CoreError::AdmissionCapacity(kind));
    assert(!(kind is RetainedHomes) ==> classified is Err); // checks binding_core_error_rule with binding_error_client::check_binding_core_error in binding_error::binding_core_mapping_preserves_capacity_kind_and_fallback_text
    let homes = classify_binding_core_error(CoreError::AdmissionCapacity(CapacityKind::RetainedHomes));
    let sessions = classify_binding_core_error(CoreError::AdmissionCapacity(CapacityKind::ActiveSessions));
    assert(homes is Ok && homes->Ok_0 is GlobalCapacityReached);
    assert(sessions is Err && sessions->Err_0 == CoreError::AdmissionCapacity(CapacityKind::ActiveSessions));
}

}
