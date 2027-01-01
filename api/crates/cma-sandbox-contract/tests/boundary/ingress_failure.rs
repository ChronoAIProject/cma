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

#[tokio::test]
async fn composed_source_keeps_its_exact_result_or_refuses_foreign_custody() {
    use cma_sandbox_contract::ingress_budget::{
        AdmittedOperation, AllocationPlan, ClassBounds, IngressBudget, IngressClass,
        IngressOwnershipPolicy, IngressWorkScope,
    };

    let root = IngressBudget::new(32 * 1024);
    let outside = IngressBudget::new(32 * 1024);
    let plan = AllocationPlan::checked("source result", &[1024]).unwrap();
    let bounds = ClassBounds::new(root.capacity_bytes(), plan, plan).unwrap();
    let policy = IngressOwnershipPolicy::new_admitted(root.clone(), bounds).unwrap();
    let foreign = IngressOwnershipPolicy::new_admitted(outside.clone(), bounds).unwrap();
    let baseline = root.available_bytes();
    let foreign_baseline = outside.available_bytes();

    let original = AdmissionRefusal::AtCapacity { phase: "upstream storage" };
    let refused = AdmittedOperation::<u16>::from_owned(
        &policy, IngressClass::Data, plan, |_| async { Err(original.into()) },
    )
    .unwrap()
    .await
    .unwrap_err();
    assert_eq!(refused.refusal(), Some(original));
    assert_eq!(root.available_bytes(), baseline);

    let source = IngressWorkScope::new(foreign.admit(IngressClass::Data, plan).unwrap());
    let foreign_value = source.initialize_owned(|| 17u16);
    drop(source);
    let refused = AdmittedOperation::from_owned(
        &policy, IngressClass::Data, plan, |_| async { Ok(foreign_value) },
    )
    .unwrap()
    .await
    .unwrap_err();
    assert_eq!(
        refused.refusal(),
        Some(AdmissionRefusal::InvalidPlan { phase: "source result ownership" }),
    );
    assert_eq!(root.available_bytes(), baseline);
    assert_eq!(outside.available_bytes(), foreign_baseline);
}

#[tokio::test]
async fn diagnostic_ownership_refusals_keep_the_selected_phase() {
    use cma_sandbox_contract::ingress_budget::{
        diagnostic::OperationError, AdmittedOperation, AllocationPlan, ClassBounds, IngressBudget,
        IngressClass, IngressOwnershipPolicy, IngressWorkScope,
    };
    use std::sync::atomic::{AtomicBool, Ordering};

    let root = IngressBudget::new(32 * 1024);
    let separate = IngressBudget::new(32 * 1024);
    let plan = AllocationPlan::checked("diagnostic fixture", &[2048]).unwrap();
    let bounds = ClassBounds::new(root.capacity_bytes(), plan, plan).unwrap();
    let policy = IngressOwnershipPolicy::new_admitted(root.clone(), bounds).unwrap();
    let foreign = IngressOwnershipPolicy::new_admitted(separate.clone(), bounds).unwrap();
    let baseline = root.available_bytes();
    let foreign_baseline = separate.available_bytes();
    let polled = AtomicBool::new(false);
    let owned = IngressWorkScope::new(foreign.admit(IngressClass::Data, plan).unwrap());
    let invalid = owned.initialize_owned(|| async {
        polled.store(true, Ordering::Relaxed);
        true
    });
    drop(owned);
    let error = invalid.resolve_diagnostic_bool(&policy, IngressClass::Data).await.unwrap_err();
    assert_eq!(error, AdmissionRefusal::InvalidPlan { phase: "diagnostic operation ownership" });
    assert!(!polled.load(Ordering::Relaxed));
    assert_eq!(separate.available_bytes(), foreign_baseline);

    let outside_error = AdmittedOperation::<()>::new(&foreign, IngressClass::Data, plan, |_| async {
        Err(cma_sandbox_contract::error::AdapterError::Unavailable(String::new()))
    })
    .unwrap()
    .await
    .unwrap_err();
    let source = IngressWorkScope::new(policy.admit(IngressClass::Data, plan).unwrap());
    let work = source.initialize_owned(|| async { Err::<(), _>(OperationError::Source(outside_error)) });
    drop(source);
    let error = work.resolve_source_result(&policy, IngressClass::Data).await.unwrap_err();
    assert_eq!(
        error.refusal(),
        Some(AdmissionRefusal::InvalidPlan { phase: "diagnostic source error ownership" }),
    );
    assert_eq!(root.available_bytes(), baseline);
    assert_eq!(separate.available_bytes(), foreign_baseline);
}
