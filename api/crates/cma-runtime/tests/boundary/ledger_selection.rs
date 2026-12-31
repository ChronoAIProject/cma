use cma_runtime::ledger_selection::{
    guard_inode_set_matches, guard_opening, guard_path_metadata, guard_writer_matches, ledger_open,
    selection_route, GuardOpening, LedgerOpen, SelectionProbe, SelectionRoute,
};

#[test]
fn held_writer_must_match_the_lock_slot() {
    let guard = [(1, 2), (3, 4), (5, 6)];
    assert!(guard_writer_matches(guard, (5, 6)));
    assert!(!guard_writer_matches(guard, (1, 2)));
    assert!(!guard_writer_matches(guard, (5, 7)));
    assert!(!guard_writer_matches(guard, (4, 6)));
}

#[test]
fn all_three_guarded_inodes_must_match() {
    let guard = [(1, 2), (3, 4), (5, 6)];
    assert!(guard_inode_set_matches(guard, guard));
    for index in 0..3 {
        let mut replacement = guard;
        replacement[index].0 += 1;
        assert!(!guard_inode_set_matches(guard, replacement));
        replacement = guard;
        replacement[index].1 += 1;
        assert!(!guard_inode_set_matches(guard, replacement));
    }
}

#[test]
fn only_the_admitted_store_can_open_its_generation() {
    use GuardOpening::{Hold, PublishSuccessor, VerifyExisting};
    for (store, previous) in [
        (Some(&b"other"[..]), 3),
        (None, 3),
        (Some(&b"local"[..]), 2),
        (Some(&b"local"[..]), 5),
    ] {
        assert!(matches!(
            guard_opening(store, b"local", previous, 3, 4),
            Hold
        ));
    }
    assert!(matches!(
        guard_opening(Some(b"local"), b"local", 3, 3, 4),
        PublishSuccessor
    ));
    assert!(matches!(
        guard_opening(Some(b"local"), b"local", 4, 3, 4),
        VerifyExisting
    ));
}

#[test]
fn guarded_path_slots_keep_their_original_file_requirements() {
    assert!(guard_path_metadata(0, true, false, 9));
    assert!(!guard_path_metadata(0, false, true, 1));
    for slot in [1, 2] {
        assert!(guard_path_metadata(slot, false, true, 1));
        assert!(!guard_path_metadata(slot, false, true, 0));
        assert!(!guard_path_metadata(slot, false, true, 2));
        assert!(!guard_path_metadata(slot, true, false, 1));
    }
}

#[test]
fn selection_uses_the_first_present_retained_artifact() {
    use SelectionProbe::{Conversion, Fresh, Lock, Manifest};
    use SelectionRoute::{
        Inspect, InspectUnpublished, OpenRetained, RecoverAborted, ResumeConversion, ResumeFresh,
    };
    assert!(matches!(
        selection_route(Conversion, true),
        ResumeConversion
    ));
    assert!(matches!(selection_route(Conversion, false), Inspect(Fresh)));
    assert!(matches!(selection_route(Fresh, true), ResumeFresh));
    assert!(matches!(selection_route(Fresh, false), Inspect(Manifest)));
    assert!(matches!(selection_route(Manifest, true), OpenRetained));
    assert!(matches!(selection_route(Manifest, false), Inspect(Lock)));
    assert!(matches!(selection_route(Lock, true), RecoverAborted));
    assert!(matches!(selection_route(Lock, false), InspectUnpublished));
}

#[test]
fn retained_selection_must_keep_its_original_writer() {
    use LedgerOpen::{Fresh, Hold, Legacy, Retained};
    assert!(matches!(
        ledger_open(Some("retained"), Some("writer"), Some("conversion"), true),
        Retained("retained", "writer", Some("conversion")),
    ));
    assert!(matches!(
        ledger_open(Some("retained"), None::<&str>, Some("conversion"), true),
        Hold,
    ));
    assert!(matches!(
        ledger_open(None::<&str>, Some("writer"), None::<&str>, true),
        Fresh(Some("writer")),
    ));
    assert!(matches!(
        ledger_open(None::<&str>, Some("writer"), None::<&str>, false),
        Legacy,
    ));
}
