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

#[test]
fn container_layout_uses_the_original_checked_counts() {
    use cma_sandbox_contract::ingress_budget::{
        sizing::{array_bytes, channel_bytes_checked},
        sizing_rules::channel_capacity,
        AdmissionRefusal,
    };

    assert_eq!(array_bytes::<u16>(7).unwrap(), 14);
    assert!(array_bytes::<u16>(usize::MAX).is_err());
    assert_eq!(array_bytes::<()>(usize::MAX).unwrap(), 0);
    assert_eq!(channel_capacity(33, 3, 64, 2, 12, 4, 11), Some(571));
    assert_eq!(channel_capacity(17, 1, 32, 2, 12, 4, 11), Some(251));
    assert_eq!(channel_capacity(1, usize::MAX, 64, 0, 0, 0, 0), None);

    let fixed_bytes = 3 * 128
        + size_of::<tokio::sync::Notify>()
        + size_of::<tokio::sync::Semaphore>()
        + size_of::<[usize; 8]>();
    let slots = if usize::BITS == 64 { 32 } else { 16 };
    let block_bytes = slots * size_of::<u16>() + 4 * size_of::<usize>() + align_of::<u16>();
    assert_eq!(channel_bytes_checked::<u16>(slots + 1, 3), Ok(7 * block_bytes + fixed_bytes));
    assert_eq!(
        channel_bytes_checked::<u16>(1, usize::MAX),
        Err(AdmissionRefusal::InvalidPlan { phase: "bounded channel layout" }),
    );
}

#[test]
fn class_pool_storage_keeps_the_target_layout_and_refusal() {
    use cma_sandbox_contract::ingress_budget::{
        sizing::semaphore_storage_bytes, sizing_rules::semaphore_storage_capacity, AdmissionRefusal,
    };
    use tokio::sync::Semaphore;

    let expected = if cfg!(any(target_os = "linux", target_vendor = "apple")) {
        #[cfg(target_vendor = "apple")]
        let lock_bytes = size_of::<libc::pthread_mutex_t>();
        #[cfg(not(target_vendor = "apple"))]
        let lock_bytes = 0;
        Ok(size_of::<Semaphore>() + 2 * size_of::<usize>() + align_of::<Semaphore>() + lock_bytes)
    } else {
        Err(AdmissionRefusal::InvalidPlan {
            phase: "unsupported class pool layout",
        })
    };
    assert_eq!(semaphore_storage_bytes(), expected);
    assert_eq!(
        semaphore_storage_capacity(false, usize::MAX, 5, 7, 11),
        Err("unsupported class pool layout"),
    );
    assert_eq!(semaphore_storage_capacity(true, 3, 5, 7, 11), Ok(26));
    assert_eq!(
        semaphore_storage_capacity(true, usize::MAX, 5, 7, 11),
        Err("semaphore storage"),
    );
}

#[test]
fn installed_class_bounds_refuse_a_changed_floor_or_attachment_limit() {
    use cma_sandbox_contract::ingress_budget::{
        AdmissionRefusal, AllocationPlan, ClassBounds, IngressBudget, IngressOwnershipPolicy,
    };

    let root = IngressBudget::new(8192);
    let control = AllocationPlan::checked("control", &[64]).unwrap();
    let transform = AllocationPlan::checked("transformation", &[128]).unwrap();
    let bounds = ClassBounds::new(root.capacity_bytes(), control, transform).unwrap();
    let installed = bounds.with_attachment_limit(1).unwrap();
    let policy = IngressOwnershipPolicy::new_admitted(root.clone(), installed).unwrap();
    let swapped = ClassBounds::new(root.capacity_bytes(), transform, control)
        .unwrap()
        .with_attachment_limit(1)
        .unwrap();
    let metadata = AllocationPlan::checked("additional resident storage", &[1]).unwrap();
    let more_storage = installed.with_process_storage(metadata).unwrap();
    let other_limit = bounds.with_attachment_limit(2).unwrap();
    for requested in [swapped, more_storage, bounds, other_limit] {
        assert!(matches!(
            IngressOwnershipPolicy::new_admitted(root.clone(), requested),
            Err(AdmissionRefusal::InvalidPlan {
                phase: "conflicting class bounds"
            }),
        ));
    }
    assert_eq!(policy.bounds(), installed);
    assert_eq!(
        IngressOwnershipPolicy::new_admitted(root, installed)
            .unwrap()
            .bounds(),
        installed,
    );
}

#[test]
fn scope_extension_preserves_layout_first_and_original_overflow_phase() {
    use cma_sandbox_contract::ingress_budget::{
        sizing_rules::scope_extension_storage, AdmissionRefusal, AllocationPlan, ClassBounds,
        IngressBudget, IngressClass, IngressOwnershipPolicy, IngressWorkScope,
    };

    assert_eq!(
        scope_extension_storage(false, "extra", usize::MAX, 5, 13),
        Err("unsupported scope extension platform layout"),
    );
    assert_eq!(
        scope_extension_storage(true, "extra", 3, 5, 13),
        Ok(21),
    );
    assert_eq!(
        scope_extension_storage(true, "extra", usize::MAX, 5, 13),
        Err("extra"),
    );
    let root = IngressBudget::new(8192);
    let floor = AllocationPlan::checked("resident floor", &[64]).unwrap();
    let bounds = ClassBounds::new(root.capacity_bytes(), floor, floor).unwrap();
    let policy = IngressOwnershipPolicy::new_admitted(root.clone(), bounds).unwrap();
    let scope = IngressWorkScope::new(policy.admit(IngressClass::Data, floor).unwrap());
    let original = scope.requested_bytes();
    let before = root.available_bytes();
    let too_large = AllocationPlan::checked("extra", &[u32::MAX as usize]).unwrap();
    assert_eq!(
        scope.admit_extra(&policy, IngressClass::Data, too_large),
        Err(AdmissionRefusal::InvalidPlan { phase: "extra" }),
    );
    assert_eq!(scope.requested_bytes(), original);
    let payload = AllocationPlan::checked("extra", &[21]).unwrap();
    scope.admit_extra(&policy, IngressClass::Data, payload).unwrap();
    assert!(scope.requested_bytes() > original + 21);
    assert_eq!(
        scope.requested_bytes() - original,
        before - root.available_bytes(),
    );
}

#[test]
fn process_storage_reports_only_the_added_bytes() {
    use cma_sandbox_contract::ingress_budget::{AllocationPlan, ClassBounds, IngressBudget};

    let root = IngressBudget::new(8192);
    let floor = AllocationPlan::checked("floor", &[64]).unwrap();
    let bounds = ClassBounds::new(root.capacity_bytes(), floor, floor).unwrap();
    assert_eq!(bounds.process_storage_bytes(), 0);
    let first = bounds
        .with_process_storage(AllocationPlan::checked("first", &[29]).unwrap())
        .unwrap();
    assert_eq!(first.process_storage_bytes(), 29);
    let second = first
        .with_process_storage(AllocationPlan::checked("second", &[13]).unwrap())
        .unwrap();
    assert_eq!(second.process_storage_bytes(), 42);
}

#[test]
fn class_pool_allowance_matches_three_semaphores() {
    use cma_sandbox_contract::ingress_budget::{
        sizing::semaphore_storage_bytes,
        sizing_rules::{class_pool_capacity, resident_bootstrap_capacity},
        AllocationPlan, ClassBounds, IngressBudget, IngressOwnershipPolicy,
    };

    assert_eq!(class_pool_capacity(53), Some(159));
    assert_eq!(class_pool_capacity((u32::MAX / 3) as usize + 1), None);
    assert_eq!(resident_bootstrap_capacity(69, 41), 28);
    assert_eq!(resident_bootstrap_capacity(41, 41), 0);
    let root = IngressBudget::new(8192);
    let bootstrap = root.bootstrap_bytes();
    let floor = AllocationPlan::checked("resident floor", &[64]).unwrap();
    let bounds = ClassBounds::new(root.capacity_bytes(), floor, floor).unwrap();
    let _policy = IngressOwnershipPolicy::new_admitted(root.clone(), bounds).unwrap();
    let class_storage = 3 * semaphore_storage_bytes().unwrap();
    assert_eq!(bounds.metadata_bytes(), bootstrap + class_storage);
    assert_eq!(root.metadata_bytes(), bootstrap + class_storage);
    assert_eq!(
        root.capacity_bytes() - root.available_bytes(),
        bootstrap + class_storage,
    );
}

#[test]
fn component_allowance_preserves_both_arc_layouts() {
    use cma_sandbox_contract::ingress_budget::{
        sizing::component_shared_owner_bytes, sizing_rules::component_owner_capacity,
        IngressReservation,
    };
    use std::sync::atomic::AtomicUsize;

    #[repr(C, align(2))]
    struct ArcLayout<T> {
        strong: AtomicUsize,
        weak: AtomicUsize,
        value: T,
    }

    #[repr(align(64))]
    struct Aligned;

    let expected = size_of::<ArcLayout<Aligned>>() + size_of::<ArcLayout<IngressReservation>>();
    assert_eq!(component_shared_owner_bytes::<Aligned>(), Ok(expected));
    assert_eq!(component_owner_capacity(71, 53), Some(124));
    assert_eq!(component_owner_capacity(u32::MAX as usize - 1, 1), Some(u32::MAX as usize));
    assert_eq!(component_owner_capacity(u32::MAX as usize, 1), None);
}

#[test]
fn shared_owner_charge_includes_both_arcs() {
    use cma_sandbox_contract::ingress_budget::{
        sizing::shared_owner_bytes, sizing_rules::shared_owner_capacity, ReservationBundle,
    };
    use std::sync::atomic::AtomicUsize;

    #[repr(C, align(2))]
    struct ArcLayout<T> {
        strong: AtomicUsize,
        weak: AtomicUsize,
        value: T,
    }

    let expected = size_of::<ArcLayout<[u8; 41]>>() + size_of::<ArcLayout<ReservationBundle>>();
    assert_eq!(shared_owner_bytes::<[u8; 41]>(), expected);
    assert_eq!(shared_owner_capacity(71, 53), 124);
    assert_eq!(shared_owner_capacity(usize::MAX - 3, 3), usize::MAX);
}

#[test]
fn attachment_limit_refuses_zero_and_preserves_the_supplied_maximum() {
    use cma_sandbox_contract::{
        error::AdapterError,
        ingress_budget::{AllocationPlan, ClassBounds, IngressBudget},
    };

    let root = IngressBudget::new(8192);
    let floor = AllocationPlan::checked("floor", &[64]).unwrap();
    let bounds = ClassBounds::new(root.capacity_bytes(), floor, floor).unwrap();
    assert!(matches!(bounds.with_attachment_limit(0), Err(AdapterError::Rejected(_))));
    assert_eq!(bounds.maximum_attachments(), None);
    let limited = bounds.with_attachment_limit(usize::MAX).unwrap();
    assert_eq!(limited.maximum_attachments(), Some(usize::MAX));
    assert_eq!(limited.metadata_bytes(), bounds.metadata_bytes());
    assert_eq!(limited.data_bytes(), bounds.data_bytes());
    assert_eq!(limited.with_attachment_limit(1).unwrap().maximum_attachments(), Some(1));
}

#[tokio::test]
async fn source_future_charge_covers_work_box_and_scope() {
    use cma_sandbox_contract::ingress_budget::{
        sizing::{shared_owner_bytes, ClassBounds},
        sizing_rules::source_operation_storage,
        AdmittedOperation, AdmissionRefusal, AllocationPlan, IngressBudget, IngressClass,
        IngressOwnershipPolicy,
    };
    use std::sync::atomic::{AtomicBool, Ordering};

    assert_eq!(source_operation_storage("source fixture", 11, 23, 47), Ok(81));
    let limit = u32::MAX as usize;
    assert_eq!(source_operation_storage("limit", limit - 2, 1, 1), Ok(limit));
    assert_eq!(source_operation_storage("overflow", limit - 2, 1, 2), Err("overflow"));

    let root = IngressBudget::new(32 * 1024);
    let working = AllocationPlan::checked("source fixture", &[1024]).unwrap();
    let bounds = ClassBounds::new(root.capacity_bytes(), working, working).unwrap();
    let policy = IngressOwnershipPolicy::new_admitted(root.clone(), bounds).unwrap();
    let invoked = AtomicBool::new(false);
    let overflow = AllocationPlan::checked("original operation phase", &[limit]).unwrap();
    let refusal = AdmittedOperation::<u8>::new(&policy, IngressClass::Data, overflow, |_| {
        invoked.store(true, Ordering::Relaxed);
        async { Ok(17) }
    })
    .unwrap_err();
    assert_eq!(
        refusal.refusal(),
        Some(AdmissionRefusal::InvalidPlan { phase: "original operation phase" }),
    );
    assert!(!invoked.load(Ordering::Relaxed));

    let baseline = root.available_bytes();
    let operation = AdmittedOperation::new(&policy, IngressClass::Data, working, |_| async {
        std::future::ready(()).await;
        Ok(17u8)
    })
    .unwrap();
    let charged = operation.requested_bytes();
    assert_eq!(root.available_bytes(), baseline - charged);
    assert!(charged > working.requested_bytes() + shared_owner_bytes::<()>());
    let result = operation.await.unwrap();
    assert_eq!(*result, 17);
    drop(result);
    assert_eq!(root.available_bytes(), baseline);
}
