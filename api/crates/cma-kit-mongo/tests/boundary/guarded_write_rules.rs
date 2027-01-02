use cma_kit_mongo::guarded_write_rules::{
    lifecycle_preemption, lifecycle_write_fence, lifecycle_write_filter, LifecycleFenceRead,
    LifecycleLeasePredicate, LifecyclePreemption,
};

#[test]
fn lifecycle_filter_preserves_status_lease_and_caller_constraints() {
    let terminal = ["retired", "deleted", "removed"];
    let exact = lifecycle_write_filter("row", "deleting", terminal, Some(12), Some("guard"));
    assert_eq!(exact.id, "row");
    assert_eq!(exact.status, "deleting");
    assert_eq!(exact.nonterminal, terminal);
    assert_eq!(exact.additional, Some("guard"));
    assert_eq!(exact.status_type, "string");
    assert_eq!(
        exact.lease,
        LifecycleLeasePredicate::Exact {
            fence: 12,
            scalar_types: ["int", "long"]
        },
    );
    let vacant = lifecycle_write_filter::<&str>("row", "deleting", terminal, None, None);
    assert_eq!(vacant.additional, None);
    assert_eq!(
        vacant.lease,
        LifecycleLeasePredicate::Vacant {
            envelope_types: ["missing", "null"]
        },
    );
}

#[test]
fn fence_read_distinguishes_a_later_writer_from_absent_custody() {
    use LifecycleFenceRead::{Current, Stale, Superseded};

    assert_eq!(lifecycle_write_fence(None, Some(12)), Superseded);
    assert_eq!(lifecycle_write_fence(Some(None), Some(12)), Superseded);
    assert_eq!(lifecycle_write_fence(Some(Some(12)), None), Stale);
    assert_eq!(lifecycle_write_fence(Some(Some(11)), Some(12)), Stale);
    assert_eq!(lifecycle_write_fence(Some(Some(13)), Some(12)), Stale);
    assert_eq!(lifecycle_write_fence(Some(Some(12)), Some(12)), Current);
}

#[test]
fn preemption_increments_the_exact_predecessor_once() {
    assert_eq!(
        lifecycle_preemption(None, false),
        Some(LifecyclePreemption {
            current: None,
            next: 1,
            create_set: true
        }),
    );
    assert_eq!(
        lifecycle_preemption(Some(i64::MAX - 1), true),
        Some(LifecyclePreemption {
            current: Some(i64::MAX - 1),
            next: i64::MAX,
            create_set: false
        }),
    );
    assert_eq!(lifecycle_preemption(Some(i64::MAX), true), None);
}
