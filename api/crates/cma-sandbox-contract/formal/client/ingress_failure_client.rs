use cma_sandbox_contract::ingress_budget::failure::{diagnostic_owner, initialized_reservation, reservation_result, source_result_custody, AdmissionRefusal};
use vstd::prelude::*;

verus! {

pub fn check_ingress_capacity_refusal(capacity_phase: &'static str, invalid_phase: &'static str) {
    let capacity = AdmissionRefusal::AtCapacity { phase: capacity_phase }.is_capacity();
    let invalid = AdmissionRefusal::InvalidPlan { phase: invalid_phase }.is_capacity();
    assert(capacity && !invalid); // checks ingress_refusal_capacity_rule with ingress_failure_client::check_ingress_capacity_refusal in ingress_failure::admission_refusal_keeps_its_class_and_phase
}

}

verus! {

pub fn check_ingress_refusal_display() {
    let source = AdmissionRefusal::AtCapacity { phase: "ingress" };
    let capacity = source.display_parts();
    assert(capacity == ("ingress allocation capacity exhausted during ", "ingress")); // checks ingress_refusal_display_rule with ingress_failure_client::check_ingress_refusal_display in ingress_failure::admission_refusal_keeps_its_class_and_phase
    let invalid = AdmissionRefusal::InvalidPlan { phase: "layout" }.display_parts();
    assert(invalid == ("ingress allocation plan exceeds its supported bounds during ", "layout"));
}

pub fn check_reservation_result() {
    let capacity_refusal = AdmissionRefusal::AtCapacity { phase: "observed acquisition" };
    let split_refusal = AdmissionRefusal::InvalidPlan { phase: "observed split" };
    let at_capacity = reservation_result(None::<u16>, capacity_refusal);
    let invalid_split = reservation_result(None::<u16>, split_refusal);
    assert(at_capacity == Err(capacity_refusal) && invalid_split == Err(split_refusal)); // checks reservation_result_rule with ingress_failure_client::check_reservation_result in ingress_failure::reservation_outcomes_keep_the_original_owner_or_refusal
    let acquired = reservation_result(Some(17u16), capacity_refusal);
    assert(acquired == Ok(17u16));
}

pub fn check_initialized_reservation() {
    let refusal = AdmissionRefusal::InvalidPlan { phase: "decode retained value" };
    let failed = initialized_reservation(Err::<u16, _>(refusal), 19u8);
    assert(failed == Err(refusal)); // checks initialized_reservation_rule with ingress_failure_client::check_initialized_reservation in ingress_failure::static_initialization_preserves_payload_or_exact_refusal
    let success = initialized_reservation(Ok(29u16), 41u8);
    assert(success == Ok((29u16, 41u8)));
}

pub fn check_source_result_custody() {
    let unowned_error = source_result_custody(Err::<u16, u8>(17u8), Err(false));
    let invalid = AdmissionRefusal::InvalidPlan { phase: "source result ownership" };
    assert(unowned_error == Err(invalid)); // checks source_result_custody_rule with ingress_failure_client::check_source_result_custody in ingress_failure::composed_source_keeps_its_exact_result_or_refuses_foreign_custody
    let unowned_value = source_result_custody(Ok::<u16, u8>(29u16), Ok(false));
    let wrong_observation = source_result_custody(Ok::<u16, u8>(29u16), Err(true));
    assert(unowned_value == Err(invalid) && wrong_observation == Err(invalid));
    let owned_error = source_result_custody(Err::<u16, u8>(17u8), Err(true));
    let owned_value = source_result_custody(Ok::<u16, u8>(29u16), Ok(true));
    assert(owned_error == Ok(Err(17u8)) && owned_value == Ok(Ok(29u16)));
}

pub fn check_diagnostic_owner() {
    let operation = AdmissionRefusal::InvalidPlan { phase: "diagnostic operation ownership" };
    let source = AdmissionRefusal::InvalidPlan { phase: "diagnostic source error ownership" };
    let refused = diagnostic_owner(31u8, false, source);
    assert(refused == Err(source)); // checks diagnostic_owner_rule with ingress_failure_client::check_diagnostic_owner in ingress_failure::diagnostic_ownership_refusals_keep_the_selected_phase
    let unowned_operation = diagnostic_owner(41u8, false, operation);
    assert(unowned_operation == Err(operation));
    let owned = diagnostic_owner(47u8, true, operation);
    assert(owned == Ok(47u8));
}

}
