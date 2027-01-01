use cma_sandbox_contract::ingress_budget::{
    admitted_error::{AdmittedError, AdmittedErrorDisplay},
    failure::AdmissionRefusal,
};
use vstd::prelude::*;

verus! {

pub fn check_admitted_refusal() {
    let source = AdmissionRefusal::AtCapacity { phase: "ingress" };
    let error = AdmittedError::<u32>::Refused(source);
    let retained = error.refusal();
    assert(retained == Some(source)); // checks admitted_refusal_rule with admitted_error_client::check_admitted_refusal in admitted_error::admitted_error_preserves_the_actual_owner_and_static_variants
    let owned = AdmittedError::Adapter(42u32).refusal();
    assert(owned is None);
}

pub fn check_admitted_owner() {
    let owned = AdmittedError::Adapter(42u32);
    let value = owned.owner();
    assert(value matches Some(owner) && *owner == 42); // checks admitted_owner_rule with admitted_error_client::check_admitted_owner in admitted_error::admitted_error_preserves_the_actual_owner_and_static_variants
    let static_error = AdmittedError::<u32>::Unavailable("waiting");
    let missing = static_error.owner();
    assert(missing is None);
}

pub fn check_admitted_display() {
    let fixed = AdmittedError::<u32>::Unsupported("hint");
    let shown = fixed.display_case();
    assert(shown == AdmittedErrorDisplay::Message("runtime capability is not supported: ", "hint")); // checks admitted_display_rule with admitted_error_client::check_admitted_display in admitted_error::admitted_error_preserves_the_actual_owner_and_static_variants
    let owned = AdmittedError::Adapter(42u32);
    let retained = owned.display_case();
    assert(retained matches AdmittedErrorDisplay::Adapter(owner) && *owner == 42);
}

}
