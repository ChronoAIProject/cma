use cma_pools::{
    decode_pool_op_lease, encode_pool_op_lease, encode_pool_preempt_lease_template,
    pool_op_kind_label, pool_op_lease_fences, pool_op_phase_label,
    warm_pool::{PoolOpKind, PoolOpLease},
    PoolOpLeaseFieldError,
};
use cma_sandbox_domain::OpExecPhase;
use mongodb::bson::{doc, Bson};

#[test]
fn stored_fences_preserve_a_distinct_origin() {
    assert_eq!(pool_op_lease_fences(9, 9), Ok((9, None)));
    assert_eq!(pool_op_lease_fences(9, 4), Ok((9, Some(4))));
    assert_eq!(
        pool_op_lease_fences(i64::MAX as u64, i64::MAX as u64),
        Ok((i64::MAX, None)),
    );
    assert_eq!(
        pool_op_lease_fences(u64::MAX, u64::MAX),
        Err(PoolOpLeaseFieldError("op_fence")),
    );
    assert_eq!(
        pool_op_lease_fences(9, u64::MAX),
        Err(PoolOpLeaseFieldError("admitted_fence")),
    );
}

#[test]
fn operation_lease_labels_match_the_stored_schema() {
    for (kind, name) in [
        (PoolOpKind::PrepareCandidate, "prepare_candidate"),
        (PoolOpKind::PromoteCandidate, "promote_candidate"),
        (PoolOpKind::EnsureColdPool, "ensure_cold_pool"),
        (PoolOpKind::ResizePool, "resize_pool"),
        (PoolOpKind::DrainPool, "drain_pool"),
        (PoolOpKind::RetirePool, "retire_pool"),
    ] {
        assert_eq!(pool_op_kind_label(kind), name);
    }
    assert_eq!(pool_op_phase_label(OpExecPhase::Executing), "executing");
    assert_eq!(
        pool_op_phase_label(OpExecPhase::FencingRollback),
        "fencing_rollback"
    );
}

#[test]
fn stored_operation_lease_payload_preserves_width_and_order() {
    let first = PoolOpLease::successor(
        None,
        "admin-resize".into(),
        PoolOpKind::ResizePool,
        "member-a".into(),
        40,
    )
    .unwrap();
    let mut next = first.take_over("member-b".into(), 60).unwrap();
    next.phase = OpExecPhase::FencingRollback;
    let expected = doc! {
        "op_id": "admin-resize",
        "op_kind": "resize_pool",
        "op_fence": 2_i64,
        "owner_member": "member-b",
        "lease_until_ms": 5_060_i64,
        "deadline_at_ms": 60_040_i64,
        "phase": "fencing_rollback",
        "admitted_fence": 1_i64,
    };
    let encoded = encode_pool_op_lease(&next).unwrap();
    assert_eq!(encoded.to_vec().unwrap(), expected.to_vec().unwrap());
    let mut overflow = next.clone();
    overflow.op_fence = i64::MAX as u64 + 1;
    assert_eq!(
        encode_pool_op_lease(&overflow),
        Err(PoolOpLeaseFieldError("op_fence"))
    );

    let template = encode_pool_preempt_lease_template(
        "admin-resize",
        PoolOpKind::ResizePool,
        "member-b",
        Some(1),
        5_060,
        60_040,
        OpExecPhase::FencingRollback,
    )
    .unwrap();
    let mut expected_template = expected;
    expected_template.remove("op_fence");
    assert_eq!(
        template.to_vec().unwrap(),
        expected_template.to_vec().unwrap(),
    );
    assert_eq!(
        encode_pool_preempt_lease_template(
            "admin-resize",
            PoolOpKind::ResizePool,
            "member-b",
            Some(u64::MAX),
            5_060,
            60_040,
            OpExecPhase::FencingRollback,
        ),
        Err(PoolOpLeaseFieldError("admitted_fence")),
    );
}

#[test]
fn stored_operation_lease_reads_both_fences_and_refuses_wrong_shapes() {
    let mut payload = doc! {
        "op_id": "admin-resize", "op_kind": "resize_pool", "op_fence": 7_i64,
        "owner_member": "member-b", "lease_until_ms": 5_060_i64, "deadline_at_ms": 60_040_i64,
        "phase": "fencing_rollback", "admitted_fence": 3_i64,
    };
    let decoded = decode_pool_op_lease(&doc! {"op_lease": &payload})
        .unwrap()
        .unwrap();
    assert_eq!(decoded.op_fence, 7);
    assert_eq!(decoded.originating_fence(), 3);
    assert_eq!(decoded.op_id, "admin-resize");
    assert_eq!(decoded.op_kind, PoolOpKind::ResizePool);
    assert_eq!(decoded.owner_member, "member-b");
    assert_eq!(decoded.lease_until_ms, 5_060);
    assert_eq!(decoded.deadline_at_ms, 60_040);
    assert_eq!(decoded.phase, OpExecPhase::FencingRollback);
    payload.remove("admitted_fence");
    assert_eq!(
        decode_pool_op_lease(&doc! {"op_lease": &payload})
            .unwrap()
            .unwrap()
            .originating_fence(),
        7
    );
    let mut narrow = payload.clone();
    narrow.insert("op_fence", 7_i32);
    narrow.insert("admitted_fence", Bson::Null);
    assert_eq!(
        decode_pool_op_lease(&doc! {"op_lease": &narrow}),
        Ok(Some(
            mongodb::bson::deserialize_from_document::<PoolOpLease>(narrow).unwrap()
        )),
    );
    for (field, value) in [
        ("unexpected", Bson::Boolean(true)),
        ("op_kind", Bson::from("ResizePool")),
        ("phase", Bson::from("rollback")),
        ("op_fence", Bson::Int64(-1)),
    ] {
        let mut malformed = payload.clone();
        malformed.insert(field, value);
        assert!(
            mongodb::bson::deserialize_from_document::<PoolOpLease>(malformed.clone()).is_err()
        );
        assert_eq!(
            decode_pool_op_lease(&doc! {"op_lease": malformed}),
            Err(PoolOpLeaseFieldError("op_lease")),
        );
    }
    payload.insert("op_fence", "seven");
    assert_eq!(decode_pool_op_lease(&doc! {}), Ok(None));
    assert_eq!(
        decode_pool_op_lease(&doc! {"op_lease": Bson::Null}),
        Ok(None)
    );
    assert_eq!(
        decode_pool_op_lease(&doc! {"op_lease": true}),
        Err(PoolOpLeaseFieldError("op_lease"))
    );
    assert_eq!(
        decode_pool_op_lease(&doc! {"op_lease": payload}),
        Err(PoolOpLeaseFieldError("op_lease"))
    );
}
