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
