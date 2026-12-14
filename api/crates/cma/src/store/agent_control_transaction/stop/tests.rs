use super::*;

#[test]
fn stop_and_delete_preserve_the_larger_work_or_operation_fence() {
    assert!(matches!(control_predecessor(&doc! {}), Ok((None, None))));
    assert_eq!(control_fence(1, 3).ok(), Some(3));
    assert_eq!(control_fence(8, 11).ok(), Some(11));
    assert_eq!(control_fence(11, 8).ok(), Some(11));
    assert_eq!(control_fence(11, 11).ok(), Some(11));
}

#[test]
fn stop_and_delete_reject_invalid_or_exhausted_work_fences() {
    let last = i64::MAX as u64;
    assert!(control_fence(1, 0).is_err());
    assert!(control_predecessor(&doc! {"op_lease": {"op_fence": 0i64}}).is_err());
    assert_eq!(control_fence(1, last - 1).ok(), Some(last - 1));
    assert!(control_fence(1, last).is_err());
    assert!(control_fence(last, 1).is_err());
    assert!(control_fence(1, u64::MAX).is_err());
}

#[test]
fn stop_or_delete_raises_authority_above_a_dispatched_startup_purge() {
    let mut previous = ActiveOpLease::successor(
        None,
        "synthetic-start".into(),
        MajorOpKind::StartAgent,
        "test-worker".into(),
        1,
    )
    .unwrap();
    previous.op_fence = 7;
    let reserved = doc! {"startup_purge_reservation": {
        "operation_id": "synthetic-start", "authority_fence": 8i64,
    }};
    assert_eq!(successor_fence(&reserved, &previous, 8).ok(), Some(9));
    assert_eq!(successor_fence(&doc! {}, &previous, 8).ok(), Some(8));
    let invalid = doc! {"startup_purge_reservation": {
        "operation_id": "synthetic-start", "authority_fence": i64::MAX,
    }};
    assert!(successor_fence(&invalid, &previous, 8).is_err());
}

#[test]
fn delete_after_failed_startup_advances_past_the_retained_receiver_fence() {
    let row = doc! {
        "op_lease": {"op_fence": 7i64},
        "agent_settled_operation": {"operation_id": "startup", "op_fence": 7i64},
        "startup_failure_receipt": {"reservation": {
            "operation_id": "startup", "write_fence": 7i64, "authority_fence": 8i64,
        }},
    };
    assert!(matches!(control_predecessor(&row), Ok((Some(7), None))));
    let authority = crate::store::agent_control_lineage::settled_startup_authority(&row, 7)
        .unwrap()
        .unwrap();
    assert_eq!(advance_fence(authority).ok(), Some(9));
}
