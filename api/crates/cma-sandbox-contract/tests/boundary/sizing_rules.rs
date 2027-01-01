use cma_sandbox_contract::ingress_budget::sizing_rules::{initial_floors_fit, with_process_floor};

#[test]
fn initial_floors_fit_handles_exact_bounds() {
    assert!(initial_floors_fit(13, 3, 5, 4));
    assert!(!initial_floors_fit(12, 3, 5, 4));
    assert!(!initial_floors_fit(13, 0, 5, 4));
    assert!(!initial_floors_fit(13, 3, 0, 4));
    assert!(!initial_floors_fit(13, usize::MAX, 5, 4));
}

#[test]
fn with_process_floor_handles_exact_bounds() {
    assert_eq!(with_process_floor(21, 4, 3, 5, 8), Some(13));
    assert_eq!(with_process_floor(20, 4, 3, 5, 8), None);
    assert_eq!(with_process_floor(21, 4, 3, usize::MAX, 1), None);
}

#[test]
fn allocation_total_keeps_exact_bytes_and_refusal_phase() {
    use cma_sandbox_contract::ingress_budget::{AdmissionRefusal, AllocationPlan};

    let phase = "combined reservation";
    let plan = AllocationPlan::checked(phase, &[7, 3]).unwrap();
    assert_eq!(plan.requested_bytes(), 10);
    assert_eq!(plan.phase(), phase);
    assert_eq!(AllocationPlan::checked(phase, &[]).unwrap().requested_bytes(), 0);
    assert_eq!(
        AllocationPlan::checked(phase, &[usize::MAX, 1]).unwrap_err(),
        AdmissionRefusal::InvalidPlan { phase },
    );
}

#[test]
fn capacity_respects_admitted_floors_and_both_permit_counts() {
    use cma_sandbox_contract::ingress_budget::{
        sizing_rules::{available_capacity, data_capacity},
        AllocationPlan, ClassBounds, IngressBudget, IngressClass, IngressOwnershipPolicy,
    };

    let root = IngressBudget::new(8192);
    let control = AllocationPlan::checked("control", &[64]).unwrap();
    let transformation = AllocationPlan::checked("transform", &[128]).unwrap();
    let bounds = ClassBounds::new(root.capacity_bytes(), control, transformation).unwrap();
    let policy = IngressOwnershipPolicy::new_admitted(root.clone(), bounds).unwrap();

    assert_eq!(bounds.data_bytes(), 8192 - 64 - 128 - root.metadata_bytes());
    let class = policy.budget(IngressClass::Control);
    assert_eq!(class.available_bytes(), 64);
    assert_eq!(
        root.available_bytes(),
        8192 - root.metadata_bytes(),
    );
    assert_eq!(available_capacity(19, Some(7)), 7);
    assert_eq!(available_capacity(7, Some(19)), 7);
    assert_eq!(available_capacity(19, None), 19);
    assert_eq!(data_capacity(15, 3, 5, 7), 0);
}

#[test]
fn permit_count_and_split_keep_the_exact_boundaries() {
    use cma_sandbox_contract::ingress_budget::{
        sizing_rules::{permit_count, split_fits},
        AllocationPlan, ClassBounds, IngressBudget, IngressClass, IngressOwnershipPolicy,
    };

    assert_eq!(permit_count(0), Some(0));
    assert_eq!(permit_count(u32::MAX as usize), Some(u32::MAX));
    if let Ok(oversize) = usize::try_from(u64::from(u32::MAX) + 1) {
        assert_eq!(permit_count(oversize), None);
    }
    assert!(split_fits(19, 19));
    assert!(!split_fits(19, 20));

    let root = IngressBudget::new(8192);
    let control = AllocationPlan::checked("control", &[64]).unwrap();
    let transform = AllocationPlan::checked("transform", &[128]).unwrap();
    let bounds = ClassBounds::new(root.capacity_bytes(), control, transform).unwrap();
    let policy = IngressOwnershipPolicy::new_admitted(root, bounds).unwrap();
    let mut reservation = policy.admit(IngressClass::Control, control).unwrap();
    let too_large = AllocationPlan::checked("excess split", &[65]).unwrap();
    assert!(reservation.split_admitted(too_large).is_err());
    assert_eq!(reservation.requested_bytes(), 64);
    let exact = reservation.split_admitted(control).unwrap();
    assert_eq!(exact.requested_bytes(), 64);
    assert_eq!(reservation.requested_bytes(), 0);
}
