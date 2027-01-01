use cma_pools::{
    mutation_permit_replicas, pending_mutation_permit, plan_mutation_permit_admission,
    warm_pool::{PermitAdmission, PoolMutationPermit},
    MutationPermitAdmission,
};

#[test]
fn mutation_permit_admission_keeps_exact_lease_fields() {
    for (now, margin, cutoff) in [
        (80, 20, 100),
        (i64::MAX, 20, i64::MAX),
        (i64::MIN, -20, i64::MIN),
        (80, -20, 60),
    ] {
        assert_eq!(
            plan_mutation_permit_admission("pool", "reconcile", "member-a", 7, now, margin),
            Some(MutationPermitAdmission {
                pool_id: "pool",
                operation: "reconcile",
                owner: "member-a",
                fence: 7,
                minimum_lease_until_ms: cutoff,
                admitting_statuses: ["preparing", "active", "draining"],
            })
        );
    }
    assert_eq!(
        plan_mutation_permit_admission("pool", "reconcile", "member-a", i64::MAX as u64, 80, 20)
            .unwrap()
            .fence,
        i64::MAX,
    );
    assert_eq!(
        plan_mutation_permit_admission(
            "pool",
            "reconcile",
            "member-a",
            i64::MAX as u64 + 1,
            80,
            20
        ),
        None
    );
}

#[test]
fn mutation_permit_readback_preserves_the_pending_permit() {
    let permit = PoolMutationPermit {
        permit_id: "permit".into(),
        op_id: "operation".into(),
        op_fence: 7,
        owner_member: "member-a".into(),
        admitted_at_ms: 80,
        target_replicas: 3,
    };
    assert_eq!(
        pending_mutation_permit(Some(permit.clone())),
        PermitAdmission::Pending(permit),
    );
    assert_eq!(pending_mutation_permit(None), PermitAdmission::Refused);
}

#[test]
fn mutation_permit_replicas_must_fit_the_original_count() {
    assert_eq!(mutation_permit_replicas(-1), None);
    assert_eq!(mutation_permit_replicas(0), Some(0));
    assert_eq!(mutation_permit_replicas(4_294_967_295), Some(4_294_967_295));
    assert_eq!(mutation_permit_replicas(4_294_967_296), None);
}
