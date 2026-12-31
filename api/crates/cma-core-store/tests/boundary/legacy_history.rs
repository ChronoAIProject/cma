use cma_core_store::legacy_history::rules::*;

#[test]
fn allocation_rejects_missing_or_foreign_record_id() {
    assert!(legacy_history_allocation("alloc-a", Some("alloc-a")));
    assert!(!legacy_history_allocation("alloc-a", Some("alloc-b")));
    assert!(!legacy_history_allocation("alloc-a", None));
}

#[test]
fn only_pre_policy_missing_counts_default_to_zero() {
    assert_eq!(
        legacy_history_count(LegacyHistoryCount::Missing, false),
        Some(0)
    );
    assert_eq!(
        legacy_history_count(LegacyHistoryCount::Missing, true),
        None
    );
    for policy in [false, true] {
        assert_eq!(
            legacy_history_count(LegacyHistoryCount::Invalid, policy),
            None
        );
        assert_eq!(
            legacy_history_count(LegacyHistoryCount::Signed(-1), policy),
            None
        );
        assert_eq!(
            legacy_history_count(LegacyHistoryCount::Signed(8), policy),
            Some(8)
        );
    }
}

#[test]
fn replay_requires_the_original_reference_and_outer_allocation() {
    let expected = LegacyReference {
        schema: 1,
        allocation: "alloc",
        kind: "late_upload_tombstone",
        target: "late",
        digest: "digest-a",
    };
    assert!(legacy_history_replay(expected, expected, Some("alloc")));
    assert!(!legacy_history_replay(expected, expected, None));
    assert!(!legacy_history_replay(expected, expected, Some("other")));
    for different in [
        LegacyReference {
            schema: 2,
            ..expected
        },
        LegacyReference {
            allocation: "other",
            ..expected
        },
        LegacyReference {
            kind: "other",
            ..expected
        },
        LegacyReference {
            target: "other",
            ..expected
        },
        LegacyReference {
            digest: "digest-b",
            ..expected
        },
    ] {
        assert!(!legacy_history_replay(expected, different, Some("alloc")));
    }
}

#[test]
fn reference_count_advances_once_or_refuses_overflow() {
    assert_eq!(legacy_history_increment(0), Some(1));
    assert_eq!(legacy_history_increment(i64::MAX - 1), Some(i64::MAX));
    assert_eq!(legacy_history_increment(i64::MAX), None);
}

#[test]
fn only_an_exact_counter_match_allows_insertion() {
    assert!(!legacy_history_match(0));
    assert!(legacy_history_match(1));
    assert!(!legacy_history_match(2));
    assert!(!legacy_history_match(u64::MAX));
}

#[test]
fn policy_digest_layout_preserves_order_and_only_optional_predecessor() {
    let layout = legacy_policy_layout();
    assert_eq!(layout.tag, "channel-history-allocation-v1");
    assert_eq!(
        layout
            .fields
            .map(|field| (field.key, field.null_if_missing)),
        [
            ("identity", false),
            ("owner", false),
            ("pin", false),
            ("config", false),
            ("first_source", false),
            ("placement", false),
            ("operation_id", false),
            ("predecessor", true),
            ("created_at_ms", false),
        ]
    );
}

#[test]
fn only_matching_legacy_policy_admits_the_digest_and_retention() {
    assert_eq!(
        legacy_policy_gate("alloc", Some("foreign"), None, None, None),
        LegacyPolicyGate::Reject
    );
    assert_eq!(
        legacy_policy_gate("alloc", Some("alloc"), None, Some("discard"), None),
        LegacyPolicyGate::ComputeDigest
    );
    for (digest, disposition) in [
        (None, Some("retain")),
        (Some("other"), Some("retain")),
        (Some("digest"), Some("discard")),
    ] {
        assert_eq!(
            legacy_policy_gate("alloc", Some("alloc"), digest, disposition, Some("digest")),
            LegacyPolicyGate::Reject
        );
    }
    assert_eq!(
        legacy_policy_gate(
            "alloc",
            Some("alloc"),
            Some("digest"),
            Some("retain"),
            Some("digest")
        ),
        LegacyPolicyGate::Retain
    );
}

#[test]
fn allocation_query_detects_ambiguity_in_the_requested_sandbox() {
    let query = legacy_history_query("sandbox");
    assert!(query.creates);
    assert_eq!(query.creation_field, "creates_sandbox");
    assert_eq!(query.sandbox_field, "record.placement.target.sandbox_id");
    assert_eq!(query.sandbox, "sandbox");
    assert_eq!(query.limit, 2);
}

#[test]
fn a_second_allocation_refuses_before_record_decode() {
    assert_eq!(legacy_history_select(None, "first"), Some("first"));
    assert_eq!(legacy_history_select(Some("first"), "second"), None);
    assert_eq!(legacy_history_select(Some("first"), "first"), None);
}

#[test]
fn the_tombstone_digest_uses_the_exact_three_ordered_values() {
    let fields = legacy_tombstone_material(Some(7), Some(2), Some(99)).unwrap();
    assert_eq!(
        fields.map(|field| (field.key, field.value)),
        [
            ("_id", 7),
            ("document_schema_version", 2),
            ("object_key", 99)
        ]
    );
    assert!(legacy_tombstone_material(None, Some(2), Some(99)).is_none());
    assert!(legacy_tombstone_material(Some(7), None, Some(99)).is_none());
    assert!(legacy_tombstone_material(Some(7), Some(2), None).is_none());
}

#[tokio::test]
async fn a_late_tombstone_is_retained_once_under_its_own_policy() {
    use super::scripted_peer::{batch, Peer};
    use cma_core_store::CoreStore;
    use layer2_core::profiles::content_digest;
    use mongodb::bson::{doc, Bson, Document};

    let record = doc! {
        "id": "alloc-a", "identity": "identity-a", "owner": "owner-a", "pin": "pin-a",
        "config": {"size": 1_i32}, "first_source": "source-a", "placement": {"kind": "new_sandbox"},
        "operation_id": "operation-a", "created_at_ms": 1000_i64,
    };
    // The policy covers nine fields in order. A missing predecessor counts as null.
    let mut material = vec![Bson::String("channel-history-allocation-v1".into())];
    for field in [
        "identity",
        "owner",
        "pin",
        "config",
        "first_source",
        "placement",
        "operation_id",
        "predecessor",
        "created_at_ms",
    ] {
        material.push(record.get(field).cloned().unwrap_or(Bson::Null));
    }
    let policy = doc! {
        "allocation_id": "alloc-a", "disposition": "retain",
        "allocation_sha256": content_digest(&material).unwrap(),
    };
    let allocation = doc! {
        "_id": "alloc-a", "document_schema_version": 1_i64, "record": record,
        "channel_history_policy": policy, "channel_history_reference_count": 4_i64,
    };
    let tombstone = doc! {
        "_id": "upload-a", "document_schema_version": 1_i64, "object_key": "object-a",
        "deleted_at": "not part of the reference",
    };
    let reference_id = content_digest(&(
        "channel-history-reference-v1",
        "alloc-a",
        "late_upload_tombstone",
        "upload-a",
    ))
    .unwrap();
    let reference_id = format!("chr_{reference_id}");

    let peer = Peer::start([]).await;
    let store = CoreStore::new(peer.client.database("peer"));
    let mut session = peer.client.start_session().await.unwrap();
    let session_id = session.id().clone();
    let allocations = |rows: Vec<Document>| batch("bridge_allocations", rows);
    let references = |rows: Vec<Document>| batch("channel_history_references", rows);

    // First arrival: count and insert the reference in the caller's session.
    peer.plan([
        allocations(vec![allocation.clone()]),
        references(vec![]),
        doc! {"ok": 1, "n": 1_i32, "nModified": 1_i32},
        doc! {"ok": 1, "n": 1_i32},
    ]);
    let retained = store
        .retain_late_upload_tombstone("sbx-a", &tombstone, &mut session)
        .await;
    assert_eq!(retained, Ok(()));
    let commands = peer.commands();
    assert_eq!(commands.len(), 4);
    for command in &commands {
        assert_eq!(command.get_document("lsid").unwrap(), &session_id);
    }
    assert_eq!(
        commands[0].get_document("filter").unwrap(),
        &doc! {"creates_sandbox": true, "record.placement.target.sandbox_id": "sbx-a"}
    );
    assert_eq!(commands[0].get_i64("limit").unwrap(), 2);
    assert_eq!(
        commands[1].get_document("filter").unwrap(),
        &doc! {"_id": &reference_id}
    );
    let update = commands[2].get_array("updates").unwrap()[0]
        .as_document()
        .unwrap();
    assert_eq!(
        update.get_document("q").unwrap(),
        &doc! {"_id": "alloc-a", "channel_history_reference_count": 4_i64}
    );
    assert_eq!(
        update.get_document("u").unwrap(),
        &doc! {"$set": {"channel_history_reference_count": 5_i64}}
    );
    let inserted = commands[3].get_array("documents").unwrap()[0]
        .as_document()
        .unwrap()
        .clone();
    assert_eq!(inserted.get_str("_id").unwrap(), reference_id);
    assert_eq!(inserted.get_str("allocation_id").unwrap(), "alloc-a");
    let reference = inserted.get_document("record").unwrap();
    assert_eq!(reference.get_str("kind").unwrap(), "late_upload_tombstone");
    assert_eq!(reference.get_str("target_id").unwrap(), "upload-a");

    // The same tombstone again finds its reference and writes nothing.
    peer.plan([
        allocations(vec![allocation.clone()]),
        references(vec![inserted.clone()]),
    ]);
    let replayed = store
        .retain_late_upload_tombstone("sbx-a", &tombstone, &mut session)
        .await;
    assert_eq!(replayed, Ok(()));
    assert_eq!(peer.commands().len(), 2);

    // A changed tombstone cannot take over the retained reference.
    let mut changed = tombstone.clone();
    changed.insert("object_key", "object-b");
    peer.plan([
        allocations(vec![allocation.clone()]),
        references(vec![inserted]),
    ]);
    let refused = store
        .retain_late_upload_tombstone("sbx-a", &changed, &mut session)
        .await;
    assert_eq!(refused, Err("legacy reference identity mismatch".into()));
    assert_eq!(peer.commands().len(), 2);

    // The policy of another allocation refuses before any reference is read.
    let mut foreign = allocation.clone();
    let record = foreign.get_document_mut("record").unwrap();
    record.insert("owner", "owner-b");
    peer.plan([allocations(vec![foreign])]);
    let refused = store
        .retain_late_upload_tombstone("sbx-a", &tombstone, &mut session)
        .await;
    assert_eq!(
        refused,
        Err("legacy history policy identity mismatch".into())
    );
    assert_eq!(peer.commands().len(), 1);

    // A count that moved in the meantime inserts nothing.
    peer.plan([
        allocations(vec![allocation]),
        references(vec![]),
        doc! {"ok": 1, "n": 0_i32, "nModified": 0_i32},
    ]);
    let refused = store
        .retain_late_upload_tombstone("sbx-a", &tombstone, &mut session)
        .await;
    assert_eq!(refused, Err("legacy reference count conflict".into()));
    assert_eq!(peer.commands().len(), 3);

    // Without an allocation nothing is retained.
    peer.plan([allocations(vec![])]);
    let absent = store
        .retain_late_upload_tombstone("sbx-a", &tombstone, &mut session)
        .await;
    assert_eq!(absent, Ok(()));
    assert_eq!(peer.commands().len(), 1);
}
