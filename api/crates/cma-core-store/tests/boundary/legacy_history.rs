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
