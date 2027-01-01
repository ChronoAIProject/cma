use cma_sandbox_contract::ingress_budget::failure::{initialized_reservation, reservation_result, AdmissionRefusal};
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

}
