use cma_runtime::indexed_deactivation_rules::InventoryContext;
use cma_runtime::retirement_guard::*;

#[test]
fn held_deactivation_boundaries() {
    let before = InventoryContext {
        store: b"store",
        generation: b"generation",
        sandbox: b"sandbox",
        home: b"home",
        roots: [b"state", b"home", b"stage"],
        admission: b"fresh",
        accounting: &[7, 42, 5, 6, 3],
        geometry: &[4096, 32, 3, 64],
    };
    let expected = [8, 42, 3, 5, 1];
    let released = InventoryContext {
        accounting: &expected,
        geometry: &[4096, 32, 5, 64],
        ..before
    };
    assert_eq!(debit_counters(before.accounting, 2, 1), Some(expected));
    assert_eq!(debit_counters(before.accounting, 4, 1), None);
    assert_eq!(debit_counters(&[i64::MAX, 3, 4, 5, 6], 1, 2), None);
    assert_eq!(debit_counters(&[1, 3, i64::MAX, 5, 6], -1, 2), None);
    assert_eq!(
        debit_counters(&[1, 3, 1, 1, 1], 1, 1),
        Some([2, 3, 0, 0, 0])
    );

    assert!(post_image(before, released, &expected));
    assert!(post_image(
        before,
        InventoryContext {
            geometry: before.geometry,
            ..released
        },
        &expected
    ));
    for different in [
        InventoryContext {
            roots: [b"state", b"other", b"stage"],
            ..released
        },
        InventoryContext {
            generation: b"future",
            ..released
        },
        InventoryContext {
            accounting: &[8, 41, 3, 5, 1],
            ..released
        },
        InventoryContext {
            geometry: &[4096, 32, 2, 64],
            ..released
        },
        InventoryContext {
            geometry: &[4096, 33, 4, 64],
            ..released
        },
        InventoryContext {
            geometry: &[4096, 32, 5, 63],
            ..released
        },
    ] {
        assert!(!post_image(before, different, &expected));
        assert_eq!(
            source_phase(before, different, &expected),
            SourcePhase::Reject
        );
    }
    assert_eq!(
        source_phase(before, before, &expected),
        SourcePhase::Original
    );
    assert_eq!(
        source_phase(before, released, &expected),
        SourcePhase::Retry
    );

    let counts = (2, 1, 1);
    let fresh = group_action(SourcePhase::Original, 4, "abc", "abc", counts);
    let replay = group_action(SourcePhase::Retry, 0, "empty", "abc", counts);
    assert_eq!(fresh, GroupAction::Delete);
    assert_eq!(replay, GroupAction::VerifyOnly);
    assert_eq!(
        group_action(SourcePhase::Original, 4, "ABC", "abc", counts),
        GroupAction::Reject
    );
    assert_eq!(
        group_action(SourcePhase::Original, 3, "abc", "abc", counts),
        GroupAction::Reject
    );
    assert_eq!(
        group_action(SourcePhase::Retry, 1, "abc", "abc", counts),
        GroupAction::Reject
    );
    assert_eq!(
        group_action(SourcePhase::Reject, 0, "", "", counts),
        GroupAction::Reject
    );

    for (row, plan) in [
        (SourceKind::Operation(2), RowPlan::DeleteOperation),
        (SourceKind::Authority, RowPlan::DeleteAuthority),
        (SourceKind::Cleanup(false), RowPlan::DeleteCleanup),
        (SourceKind::Process, RowPlan::Refuse),
    ] {
        assert_eq!(source_row_plan(fresh, row, false), RowPlan::Compare);
        assert_eq!(source_row_plan(fresh, row, true), plan);
        assert_eq!(source_row_plan(replay, row, false), RowPlan::Keep);
        assert_eq!(source_row_plan(replay, row, true), RowPlan::Keep);
    }
    assert_eq!(
        source_row_plan(replay, SourceKind::Scope, false),
        RowPlan::Compare
    );
    assert_eq!(
        source_row_plan(fresh, SourceKind::Scope, true),
        RowPlan::Keep
    );
    assert!(!single_source_write(0));
    assert!(single_source_write(1));
    assert!(!single_source_write(2));
    assert!(!empty_rescan(1));
    assert!(empty_rescan(0));
    assert!(selection_size(16_384, 16_384));
    assert!(!selection_size(16_385, 16_385));
    assert!(!selection_size(0, 0));
    assert!(!selection_size(1, 2));
    assert_eq!(
        charge_source(ReadLimit::Scan, 262_144, 268_435_455, 1),
        Some(268_435_456)
    );
    assert_eq!(charge_source(ReadLimit::Scan, 262_145, 1, 1), None);
    assert_eq!(charge_source(ReadLimit::Scan, 2, 268_435_456, 1), None);
    assert_eq!(
        charge_source(ReadLimit::Selection, 1, 33_554_431, 1),
        Some(33_554_432)
    );
    assert_eq!(charge_source(ReadLimit::Selection, 1, 33_554_432, 1), None);
    assert_eq!(charge_source(ReadLimit::Selection, 1, usize::MAX, 1), None);
    assert!(!selectable_row(SourceKind::Process));
    assert!(!selectable_row(SourceKind::Cleanup(true)));
    assert!(selectable_row(SourceKind::Cleanup(false)));
    assert!(selectable_row(SourceKind::Operation(2)));
    assert!(!selectable_row(SourceKind::Operation(3)));
    assert!(selection_sealed(1, 1, "digest", "digest"));
    assert!(!selection_sealed(0, 1, "digest", "digest"));
    assert!(!selection_sealed(1, 1, "changed", "digest"));
    assert_eq!(classify_group(None, "group"), GroupRelation::Shared);
    assert_eq!(classify_group(Some("G"), "g"), GroupRelation::Unrelated);
    assert_eq!(classify_group(Some("g"), "g"), GroupRelation::Selected);
    let groups = [String::from("one"), String::from("two")];
    assert_eq!(retired_key(&groups, "two"), Some(1));
    assert_eq!(retired_key(&groups, "Two"), None);
    assert!(snapshot_subject(
        "s",
        "s",
        "h",
        Some("h"),
        9,
        9,
        &groups,
        &[],
        "one"
    ));
    assert!(snapshot_subject(
        "s",
        "s",
        "h",
        Some("h"),
        9,
        9,
        &[],
        &groups,
        "two"
    ));
    assert!(!snapshot_subject(
        "s",
        "s",
        "h",
        Some("h"),
        9,
        10,
        &[],
        &groups,
        "two"
    ));
    assert!(!snapshot_subject(
        "s",
        "s",
        "h",
        None,
        9,
        9,
        &groups,
        &[],
        "one"
    ));
    assert!(!snapshot_subject(
        "s",
        "s",
        "h",
        Some("h"),
        9,
        9,
        &groups,
        &[],
        "three"
    ));
}
