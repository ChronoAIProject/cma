use cma_sandbox_contract::ingress_budget::failure::AdmissionRefusal;

#[test]
fn admission_refusal_keeps_its_class_and_phase() {
    let capacity = AdmissionRefusal::AtCapacity {
        phase: "decode request",
    };
    let invalid = AdmissionRefusal::InvalidPlan {
        phase: "size request",
    };
    assert!(capacity.is_capacity());
    assert!(!invalid.is_capacity());
    assert_eq!(
        capacity.to_string(),
        "ingress allocation capacity exhausted during decode request"
    );
    assert_eq!(
        invalid.to_string(),
        "ingress allocation plan exceeds its supported bounds during size request"
    );
}
