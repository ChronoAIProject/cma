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
