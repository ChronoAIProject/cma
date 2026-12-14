use super::*;

#[test]
fn stop_and_delete_preserve_the_larger_work_or_operation_fence() {
    assert!(matches!(control_predecessor(&doc! {}), Ok((None, None))));
    let mut work = layer2_core::sandbox::AgentWorkState::settled(String::new());
    work.next_fence = 3;
    assert_eq!(work.control_fence(1), Some(3));
    work.next_fence = 11;
    assert_eq!(work.control_fence(8), Some(11));
    assert_eq!(work.control_fence(11), Some(11));
    assert_eq!(work.control_fence(12), Some(12));
}

#[test]
fn stop_and_delete_reject_invalid_or_exhausted_work_fences() {
    let last = i64::MAX as u64;
    let mut work = layer2_core::sandbox::AgentWorkState::settled(String::new());
    work.next_fence = 0;
    assert!(work.control_fence(1).is_none());
    assert!(control_predecessor(&doc! {"op_lease": {"op_fence": 0i64}}).is_err());
    work.next_fence = last - 1;
    assert_eq!(work.control_fence(1), Some(last - 1));
    assert!(work.control_fence(last).is_none());
    work.next_fence = last;
    assert!(work.control_fence(1).is_none());
    work.next_fence = u64::MAX;
    assert!(work.control_fence(1).is_none());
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
