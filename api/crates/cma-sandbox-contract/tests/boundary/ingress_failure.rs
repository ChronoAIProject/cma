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

#[test]
fn reservation_outcomes_keep_the_original_owner_or_refusal() {
    use cma_sandbox_contract::ingress_budget::{
        AllocationPlan, ClassBounds, IngressBudget, IngressClass, IngressOwnershipPolicy,
    };

    let root = IngressBudget::new(8192);
    let control = AllocationPlan::checked("original control", &[64]).unwrap();
    let transformation = AllocationPlan::checked("original transformation", &[128]).unwrap();
    let bounds = ClassBounds::new(root.capacity_bytes(), control, transformation).unwrap();
    let policy = IngressOwnershipPolicy::new_admitted(root.clone(), bounds).unwrap();
    let baseline = root.available_bytes();
    let too_large = AllocationPlan::checked("observed acquisition", &[8192]).unwrap();
    assert_eq!(
        policy.admit(IngressClass::Data, too_large).unwrap_err(),
        AdmissionRefusal::AtCapacity { phase: "observed acquisition" },
    );
    assert_eq!(root.available_bytes(), baseline);

    let mut control_owner = policy.admit(IngressClass::Control, control).unwrap();
    let excess = AllocationPlan::checked("observed split", &[65]).unwrap();
    assert_eq!(
        control_owner.split_admitted(excess).unwrap_err(),
        AdmissionRefusal::InvalidPlan { phase: "observed split" },
    );
    assert_eq!(control_owner.requested_bytes(), 64);
    let exact = control_owner.split_admitted(control).unwrap();
    assert_eq!(control_owner.requested_bytes(), 0);
    assert_eq!(exact.requested_bytes(), 64);
    assert_eq!(root.available_bytes(), baseline - 64);
    drop(exact);
    assert_eq!(root.available_bytes(), baseline);
}

#[test]
fn static_initialization_preserves_payload_or_exact_refusal() {
    use cma_sandbox_contract::ingress_budget::{
        AllocationPlan, ClassBounds, IngressBudget, IngressClass, IngressOwnershipPolicy,
    };

    let root = IngressBudget::new(8192);
    let plan = AllocationPlan::checked("retained decoder", &[1024]).unwrap();
    let bounds = ClassBounds::new(root.capacity_bytes(), plan, plan).unwrap();
    let policy = IngressOwnershipPolicy::new_admitted(root.clone(), bounds).unwrap();
    let baseline = root.available_bytes();
    let mut calls = 0;

    let refusal = AdmissionRefusal::InvalidPlan { phase: "decode retained value" };
    let source = policy.admit(IngressClass::Data, plan).unwrap();
    let error = source
        .try_initialize_static(|| {
            calls += 1;
            assert_eq!(root.available_bytes(), baseline - 1024);
            Err::<u16, _>(refusal)
        })
        .unwrap_err();
    assert_eq!(error, refusal);
    assert_eq!(root.available_bytes(), baseline);

    let source = policy.admit(IngressClass::Data, plan).unwrap();
    let payload = source
        .try_initialize_static(|| {
            calls += 1;
            assert_eq!(root.available_bytes(), baseline - 1024);
            Ok(29u16)
        })
        .unwrap();
    assert_eq!(calls, 2);
    assert_eq!(*payload, 29);
    assert_eq!(root.available_bytes(), baseline - 1024);
    drop(payload);
    assert_eq!(root.available_bytes(), baseline);
}
