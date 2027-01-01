use cma_core_store::checkpoint_objects::{
    cleanup::{key_names_sandbox, rules::*},
    model::object_key,
};
use cma_kit_mongo::transactions::CommitResolution;

#[test]
fn a_failure_never_hides_an_earlier_one() {
    let steps = [Ok(2), Err("first"), Ok(1), Err("second"), Ok(0)];
    let tally = steps.into_iter().fold(CleanupTally::new(), cleanup_tally);
    assert_eq!(tally.completed, 3);
    assert_eq!(tally.first_failure, Some("first"));

    let full = CleanupTally::<&str> {
        completed: usize::MAX,
        first_failure: None,
    };
    assert_eq!(cleanup_tally(full, Ok(1)).completed, usize::MAX);
}

#[test]
fn a_cleanup_with_a_failure_gives_no_count() {
    assert_eq!(cleanup_answer(CleanupTally::<&str>::default()), Ok(0));
    let counted = cleanup_tally(CleanupTally::<&str>::new(), Ok(4));
    assert_eq!(cleanup_answer(counted), Ok(4));
    let failed = CleanupTally {
        completed: 4,
        first_failure: Some("unavailable"),
    };
    assert_eq!(cleanup_answer(failed), Err("unavailable"));
}

#[test]
fn only_a_lost_answer_reads_the_fence_again() {
    for (outcome, end) in [
        (CommitResolution::Committed, FenceCommit::Kept),
        (CommitResolution::Unknown(()), FenceCommit::Uncertain),
        (CommitResolution::Retry(()), FenceCommit::Refused),
        (CommitResolution::Failed(()), FenceCommit::Refused),
    ] {
        assert_eq!(fence_commit(&outcome), end);
    }
}

#[test]
fn too_many_archives_give_no_answer() {
    assert_eq!(HOLD_ROWS, 1_000);
    for before in [0, HOLD_ROWS - 1] {
        assert_eq!(hold_row(before, true, true), HoldRow::Held);
        assert_eq!(hold_row(before, false, true), HoldRow::Next);
        assert_eq!(hold_row(before, true, false), HoldRow::Next);
    }
    for (pending, named) in [(true, true), (true, false), (false, true), (false, false)] {
        assert_eq!(hold_row(HOLD_ROWS, pending, named), HoldRow::TooMany);
    }
}

#[test]
fn a_key_names_only_its_own_sandbox() {
    let key = object_key("sbx_fixture", "cpa_fixture");
    assert!(key_names_sandbox(&key, "sbx_fixture"));
    assert!(!key_names_sandbox(&key, "sbx_other"));
    assert!(!key_names_sandbox(&key, "sbx_fixture2"));
    let longer = key.replacen("/cpa_", "0/cpa_", 1);
    assert!(!key_names_sandbox(&longer, "sbx_fixture"));
    assert!(!key_names_sandbox(
        "cma/checkpoints/unrelated/fixture.cma",
        "sbx_fixture"
    ));
}
