use cma_sandbox_contract::ingress_budget::failure::AdmissionRefusal;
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

}
