use super::rules::retirement_fence;
use super::*;

#[test]
fn mutations_cannot_rewrite_protected_paths() {
    for mutation in [
        doc! { "$set": { "op_lease": {} } },
        doc! { "$unset": { "op_lease.op_fence": "" } },
        doc! { "$inc": { "op_lease.op_fence.child": 1 } },
        doc! { "$rename": { "other": "op_lease.op_fence" } },
        doc! { "op_lease": {} },
        doc! { "$set": ["op_lease.op_fence"] },
    ] {
        assert!(validate_mutation(&mutation, &[FENCE_PATH]).is_err());
    }
    assert!(validate_mutation(
        &doc! { "$set": { "op_lease.phase": "fencing_rollback" } },
        &[FENCE_PATH]
    )
    .is_ok());
    for path in [LEASE, STATUS, GENERATION] {
        assert!(
            validate_mutation(&doc! { "$set": { path: 4 } }, &[LEASE, STATUS, GENERATION]).is_err()
        );
    }
}

#[test]
fn stored_fences_use_nonnegative_bson_integers() {
    for fence in [Bson::Int32(4), Bson::Int64(4)] {
        assert_eq!(
            stored_fence(&doc! { LEASE: { FENCE: fence } }).unwrap(),
            Some(4)
        );
    }
    for invalid in [
        doc! { LEASE: { FENCE: -1 } },
        doc! { LEASE: { FENCE: 4.0 } },
        doc! { LEASE: {} },
        doc! { LEASE: { FENCE: Bson::Null } },
        doc! { LEASE: false },
    ] {
        assert!(stored_fence(&invalid).is_err());
    }
    assert_eq!(stored_fence(&doc! { LEASE: Bson::Null }).unwrap(), None);
    assert_eq!(stored_fence(&doc! {}).unwrap(), None);
}

#[test]
fn mutation_reports_the_first_refusal_in_document_order() {
    let invalid = |mutation| {
        validate_mutation(&mutation, &[FENCE_PATH])
            .unwrap_err()
            .to_string()
    };
    assert_eq!(
        invalid(doc! { "replace": 1, "$set": { LEASE: {} } }),
        "expected an update document"
    );
    assert_eq!(
        invalid(doc! { "replace": {}, "$set": [] }),
        "expected an update operator"
    );
    assert_eq!(
        invalid(doc! { "$rename": { "first": FENCE_PATH }, "replace": 1 }),
        "guarded mutation touches a protected lifecycle field"
    );
    assert!(validate_mutation(
        &doc! { "$rename": { "first": 4, "second": "op_lease.op_fence_more" } },
        &[FENCE_PATH],
    )
    .is_ok());
    assert!(validate_mutation(&doc! { "$set": { "first": FENCE_PATH } }, &[FENCE_PATH],).is_ok());
}

#[test]
fn stored_fence_keeps_the_exact_decode_diagnostics() {
    for (row, expected) in [
        (doc! { LEASE: false }, "invalid stored op_lease"),
        (doc! { LEASE: { FENCE: [4] } }, "invalid stored op_fence"),
        (
            doc! { LEASE: { FENCE: -1 } },
            "op_fence must not be negative",
        ),
    ] {
        assert_eq!(stored_fence(&row).unwrap_err().to_string(), expected);
    }
    assert_eq!(
        stored_fence(&doc! { LEASE: { FENCE: i64::MAX } }).unwrap(),
        Some(i64::MAX)
    );
    let stored = StoredLease::Fence(i64::MAX);
    let exhausted = retirement_fence(stored).unwrap_err();
    assert_eq!(
        invalid_fence(stored, exhausted).to_string(),
        "op_fence exceeds the BSON integer range"
    );
}

#[test]
fn lifecycle_filter_keeps_the_caller_conjunct_and_distinguishes_lease_shapes() {
    let predicate = doc! { "revision": 37, STATUS: "ready" };
    let held = lifecycle_admission_filter("sandbox", Some(9), "ready", predicate.clone()).unwrap();
    assert_eq!(held.get_str("_id").unwrap(), "sandbox");
    assert_eq!(held.get_i64(FENCE_PATH).unwrap(), 9);
    assert_eq!(
        held.get_array("$and").unwrap().as_slice(),
        &[
            Bson::Document(doc! { "status": "ready" }),
            Bson::Document(doc! { "status": { "$nin": ["retired", "deleted", "removed"] } }),
            Bson::Document(predicate),
        ]
    );
    assert_eq!(
        held.get_document("$expr").unwrap(),
        &doc! {
            "$and": [
                { "$eq": [{ "$type": "$status" }, "string"] },
                { "$in": [{ "$type": "$op_lease.op_fence" }, ["int", "long"]] },
            ],
        }
    );

    let free = lifecycle_admission_filter("sandbox", None, "ready", Document::new()).unwrap();
    assert!(free.get(FENCE_PATH).is_none());
    assert_eq!(free.get_array("$and").unwrap().len(), 2);
    assert_eq!(
        free.get_document("$expr").unwrap(),
        &doc! {
            "$and": [
                { "$eq": [{ "$type": "$status" }, "string"] },
                { "$in": [{ "$type": "$op_lease" }, ["missing", "null"]] },
            ],
        }
    );
}

#[test]
fn preempt_replacement_keeps_existing_update_fields() {
    let first = lifecycle_preemption(None, false).unwrap();
    let (filter, added) = preempt_documents(
        "sandbox",
        first,
        doc! { "owner": "new", "op_fence": 91 },
        doc! { "$inc": { "revision": 1 } },
    );
    assert_eq!(
        filter,
        doc! {
            "_id": "sandbox",
            "op_lease.op_fence": Bson::Null,
            "status": { "$nin": ["retired", "deleted", "removed"] },
        }
    );
    assert_eq!(
        added,
        doc! {
            "$inc": { "revision": 1 },
            "$set": { "op_lease": { "owner": "new", "op_fence": 1i64 } }
        }
    );

    let successor = lifecycle_preemption(Some(7), true).unwrap();
    let (filter, added) = preempt_documents(
        "sandbox",
        successor,
        doc! { "owner": "new" },
        doc! { "$set": { "status": "closing" }, "$inc": { "revision": 1 } },
    );
    assert_eq!(filter.get_i64(FENCE_PATH).unwrap(), 7);
    assert_eq!(
        added,
        doc! {
            "$set": { "status": "closing", "op_lease": { "owner": "new", "op_fence": 8i64 } },
            "$inc": { "revision": 1 },
        }
    );
}

#[test]
fn preemption_skips_only_absent_or_terminal_rows() {
    assert_eq!(preemption_row::<u8, u8>(None), None);
    for status in ["retired", "removed", "deleted"] {
        assert_eq!(preemption_row::<_, u8>(Some((7, Ok(status)))), None);
    }
    assert_eq!(preemption_row::<_, u8>(Some((7, Ok("ready")))), Some(7));
    assert_eq!(preemption_row(Some((7, Err(2u8)))), Some(7));
}

#[test]
fn guard_readback_and_match_count_keep_the_exact_outcome() {
    assert!(update_matched(2));
    assert!(update_matched(1));
    assert!(!update_matched(0));
    assert_eq!(
        lifecycle_write_fence(Some(Some(7)), Some(7)),
        LifecycleFenceRead::Current
    );
    assert_eq!(
        lifecycle_write_fence(Some(Some(8)), Some(7)),
        LifecycleFenceRead::Stale
    );
    assert_eq!(
        lifecycle_write_fence(Some(Some(8)), None),
        LifecycleFenceRead::Stale
    );
    assert_eq!(
        lifecycle_write_fence(None, Some(7)),
        LifecycleFenceRead::Superseded
    );
    assert_eq!(
        unmatched_write(FenceCheck::Current),
        UnmatchedWrite::Superseded
    );
    assert_eq!(
        unmatched_write(FenceCheck::Superseded),
        UnmatchedWrite::Superseded
    );
    assert_eq!(
        unmatched_write(FenceCheck::StaleFence),
        UnmatchedWrite::StaleFence
    );
}
