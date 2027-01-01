use cma_sandbox_contract::ingress_budget::custody_rules::{
    exact_custody_domain, exact_scope_transfer, required_custody, retained_custody_action, Attachments, Retention,
};

#[test]
fn ownership_guards_keep_root_and_attachment_independent() {
    assert!(required_custody(true, None));
    assert!(required_custody(true, Some(true)));
    assert!(!required_custody(false, None));
    assert!(!required_custody(true, Some(false)));
    assert!(!required_custody(false, Some(true)));
    assert!(exact_custody_domain(true, true));
    assert!(!exact_custody_domain(true, false));
    assert!(!exact_custody_domain(false, true));
}

#[test]
fn retention_copies_only_into_a_matching_root_with_no_target_attachment() {
    assert_eq!(retained_custody_action(true, Attachments::TargetMissing), Retention::Copy);
    assert_eq!(retained_custody_action(false, Attachments::TargetMissing), Retention::Refuse);
    assert_eq!(retained_custody_action(true, Attachments::SourceMissing), Retention::Keep);
    assert_eq!(retained_custody_action(true, Attachments::Both { same: true }), Retention::Keep);
    assert_eq!(retained_custody_action(true, Attachments::Both { same: false }), Retention::Refuse);
}

#[test]
fn scope_transfer_requires_an_exact_match() {
    assert!(exact_scope_transfer(Some(true)));
    assert!(!exact_scope_transfer(Some(false)));
    assert!(!exact_scope_transfer(None));
}

#[tokio::test]
async fn sharing_requires_the_original_result_scope() {
    use cma_sandbox_contract::ingress_budget::{
        AdmissionRefusal, AllocationPlan, ClassBounds, IngressBudget, IngressClass,
        IngressOwnershipPolicy, IngressWorkScope,
    };

    let root = IngressBudget::new(32 * 1024);
    let plan = AllocationPlan::checked("shared result", &[1024]).unwrap();
    let bounds = ClassBounds::new(root.capacity_bytes(), plan, plan).unwrap();
    let policy = IngressOwnershipPolicy::new_admitted(root.clone(), bounds).unwrap();
    let unowned = IngressWorkScope::inherit_owned(async { 41u8 }).await;
    assert!(!unowned.belongs_to(&policy));
    assert!(!unowned.shares_custody_domain(&policy));
    assert_eq!(
        unowned.into_shared_admitted().unwrap_err(),
        AdmissionRefusal::InvalidPlan { phase: "unowned result sharing" },
    );

    let unowned = IngressWorkScope::inherit_owned(async { 41u8 }).await;
    let baseline = root.available_bytes();
    let storage = policy.admit(IngressClass::Data, plan).unwrap();
    assert_eq!(
        unowned.retain_admitted(storage).unwrap_err(),
        AdmissionRefusal::InvalidPlan { phase: "result retention ownership" },
    );
    assert_eq!(root.available_bytes(), baseline);

    let scope = IngressWorkScope::new(policy.admit(IngressClass::Data, plan).unwrap());
    let owned = scope.initialize_owned(|| 41u8);
    assert!(owned.belongs_to(&policy));
    assert!(owned.shares_custody_domain(&policy));
    let shared = owned.into_shared_admitted().unwrap();
    drop(scope);
    assert_eq!(*shared, 41);
    assert_eq!(root.available_bytes(), baseline - 1024);
    drop(shared);
    assert_eq!(root.available_bytes(), baseline);
}
