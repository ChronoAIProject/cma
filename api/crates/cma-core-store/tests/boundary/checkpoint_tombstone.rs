use cma_core_store::checkpoint_tombstone::{
    checkpoint_tombstone_accepted, checkpoint_tombstone_finalization_confirmed,
    checkpoint_tombstone_id_valid, checkpoint_tombstone_key_matches,
    checkpoint_tombstone_manifest_removed, checkpoint_tombstone_may_finalize,
    checkpoint_tombstone_next_attempt, checkpoint_tombstone_object_name_offset,
    checkpoint_tombstone_reconciled, checkpoint_tombstone_retry_time,
    checkpoint_tombstone_schedule_valid, checkpoint_tombstone_schema_valid, due_tombstones,
    tombstone_settlement,
};

#[test]
fn only_unheld_archive_allows_finalization() {
    assert_eq!(
        checkpoint_tombstone_may_finalize(Ok::<_, &str>(false)),
        Ok(true)
    );
    assert_eq!(
        checkpoint_tombstone_may_finalize(Ok::<_, &str>(true)),
        Ok(false)
    );
    assert_eq!(
        checkpoint_tombstone_may_finalize(Err("archive read failed")),
        Err("archive read failed")
    );
}

#[test]
fn checkpoint_tombstone_needs_one_positive_timestamp() {
    assert!(checkpoint_tombstone_schedule_valid(0, Some(1), None));
    assert!(checkpoint_tombstone_schedule_valid(20, None, Some(1)));
    for (attempts, retry, fenced) in [
        (-1, Some(1), None),
        (21, None, Some(1)),
        (0, None, None),
        (0, Some(1), Some(1)),
        (0, Some(0), None),
        (20, None, Some(-1)),
    ] {
        assert!(!checkpoint_tombstone_schedule_valid(
            attempts, retry, fenced
        ));
    }
}

#[test]
fn checkpoint_retry_count_stops_at_twenty() {
    assert_eq!(checkpoint_tombstone_next_attempt(18), 19);
    assert_eq!(checkpoint_tombstone_next_attempt(19), 20);
    assert_eq!(checkpoint_tombstone_next_attempt(20), 20);
    assert_eq!(checkpoint_tombstone_next_attempt(i64::MAX), 20);
}

#[test]
fn checkpoint_retry_delays_match_the_original_backoff() {
    for attempts in [i64::MIN, -1, 0, 1, 2, 3, 4, 5, 6, 19, 20, i64::MAX] {
        let previous_seconds = (60_i64 * (1_i64 << attempts.clamp(0, 6))).min(3_600);
        for now in [i64::MIN, 0, 1_000, i64::MAX - 1, i64::MAX] {
            assert_eq!(
                checkpoint_tombstone_retry_time(now, attempts),
                now.saturating_add(previous_seconds * 1_000)
            );
        }
    }
}

#[test]
fn checkpoint_tombstone_id_preserves_the_original_grammar() {
    let proper = format!("cpa_{}", "a".repeat(32));
    assert!(checkpoint_tombstone_id_valid(proper.as_bytes()));
    for wrong in [
        format!("cpa_{}", "A".repeat(32)),
        format!("cpa_{}", "g".repeat(32)),
        format!("cpa_{}", "a".repeat(31)),
        format!("cpa_{}", "a".repeat(33)),
        format!("cpa-{}", "a".repeat(32)),
    ] {
        assert!(!checkpoint_tombstone_id_valid(wrong.as_bytes()));
    }
}

#[test]
fn object_base_must_name_the_exact_checkpoint() {
    let id = format!("cpa_{}", "a".repeat(32));
    let other = format!("cpa_{}", "b".repeat(32));
    assert!(checkpoint_tombstone_key_matches(&format!("{id}.cma"), &id));
    assert!(!checkpoint_tombstone_key_matches(
        &format!("{other}.cma"),
        &id
    ));
    assert!(!checkpoint_tombstone_key_matches(&format!("{id}.tmp"), &id));
}

#[test]
fn reconciliation_requires_absence_and_the_exact_retained_key() {
    assert!(checkpoint_tombstone_reconciled(true, Some("kept"), "kept"));
    assert!(!checkpoint_tombstone_reconciled(
        false,
        Some("kept"),
        "kept"
    ));
    assert!(!checkpoint_tombstone_reconciled(true, None, "kept"));
    assert!(!checkpoint_tombstone_reconciled(
        true,
        Some("other"),
        "kept"
    ));
}

#[test]
fn admission_requires_exactly_one_manifest_removal() {
    assert!(checkpoint_tombstone_manifest_removed(1));
    for deleted in [0, 2, u64::MAX] {
        assert!(!checkpoint_tombstone_manifest_removed(deleted));
    }
}

#[test]
fn only_storage_confirmation_retires_the_schedule() {
    assert!(checkpoint_tombstone_finalization_confirmed(&Ok::<_, &str>(
        true
    )));
    assert!(!checkpoint_tombstone_finalization_confirmed(
        &Ok::<_, &str>(false)
    ));
    assert!(!checkpoint_tombstone_finalization_confirmed(&Err(
        "storage unavailable"
    )));
}

#[test]
fn schema_requires_the_original_version() {
    assert!(checkpoint_tombstone_schema_valid(1));
    assert!(!checkpoint_tombstone_schema_valid(0));
    assert!(!checkpoint_tombstone_schema_valid(2));
}

#[test]
fn names_start_after_the_exact_namespace_and_owner() {
    let owner = "a".repeat(64);
    let key = format!("cma/checkpoints/{owner}/archive.cma");
    assert_eq!(
        checkpoint_tombstone_object_name_offset(key.as_bytes()),
        Some(81)
    );
    for key in [
        format!("cma/checkpoint/{owner}/archive.cma"),
        format!("cma/checkpoints/{owner}+archive.cma"),
        format!("cma/checkpoints/{owner}"),
        format!("cma/checkpoints/{}/archive.cma", "a".repeat(63)),
        format!("cma/checkpoints/A{}/archive.cma", "a".repeat(63)),
    ] {
        assert_eq!(
            checkpoint_tombstone_object_name_offset(key.as_bytes()),
            None
        );
    }
}

#[test]
fn cleanup_page_and_settlement_name_only_the_due_observed_row() {
    let page = due_tombstones(7_i64);
    assert_eq!(
        (page.field, page.comparison, page.through),
        ("next_attempt_at", "$lte", 7)
    );
    assert_eq!(page.order, [("next_attempt_at", 1), ("_id", 1)]);
    assert_eq!(page.limit, 64);

    let settlement = tombstone_settlement("cpa_1", "cma/checkpoints/key", 3, Some(5_i64), 9);
    assert_eq!(settlement.id, ("_id", "cpa_1"));
    assert_eq!(settlement.object_key, ("object_key", "cma/checkpoints/key"));
    assert_eq!(settlement.attempts, ("attempts", 3));
    assert_eq!(settlement.retry, ("next_attempt_at", Some(5)));
    assert_eq!(settlement.fence, ("deletion_fenced_at", 9));
    assert_eq!(settlement.cleared, "next_attempt_at");
}

#[test]
fn a_stored_tombstone_needs_its_schema_its_own_key_and_one_schedule() {
    let id = format!("cpa_{}", "a".repeat(32));
    let other = format!("cpa_{}", "b".repeat(32));
    let key = format!("cma/checkpoints/{}/{id}.cma", "b".repeat(64));
    let base = format!("{id}.cma");
    let accepted = |version, id: &str, key: &str, base: Option<&str>, next, fenced| {
        checkpoint_tombstone_accepted(
            version,
            id,
            key.as_bytes(),
            |offset| {
                assert_eq!(offset, 81);
                base
            },
            0,
            next,
            fenced,
        )
    };
    let found = Some(base.as_str());
    assert!(accepted(1, &id, &key, found, Some(1), None));
    assert!(accepted(1, &id, &key, found, None, Some(1)));
    assert!(!accepted(2, &id, &key, found, Some(1), None));
    assert!(!accepted(1, "cpa_short", &key, found, Some(1), None));
    // A valid identity of another checkpoint does not fit this object.
    assert!(!accepted(1, &other, &key, found, Some(1), None));
    assert!(!accepted(1, &id, &key, None, Some(1), None));
    assert!(!accepted(1, &id, &key, found, Some(1), Some(1)));
    assert!(!accepted(1, &id, &key, found, None, None));
    assert!(!checkpoint_tombstone_accepted(
        1,
        &id,
        b"other/checkpoints/name",
        |_| panic!("the name is decoded only inside the namespace"),
        0,
        Some(1),
        None,
    ));
}
