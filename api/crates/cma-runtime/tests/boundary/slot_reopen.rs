use cma_runtime::agent_slot_rules::{HeldSlot, SlotRefusal};
use cma_runtime::slot_reopen_rules::{
    dormant_reopen_usage, prepare_reopen_writer, publish_reopen_writer, reopen_admission,
    reopen_paths_match, reopen_write_confirmed, retained_reopen_matches, same_reopen_writer,
    DormantClaim, PrepareWriter, PublishWriter, ReopenPaths, ReopenWriter,
};

#[test]
fn admission_contract() {
    let dormant = [
        DormantClaim {
            slot: HeldSlot {
                id: "a",
                worktree: "/a",
            },
            operation: "batch",
        },
        DormantClaim {
            slot: HeldSlot {
                id: "b",
                worktree: "/b",
            },
            operation: "batch",
        },
    ];
    let ours = dormant_reopen_usage(&dormant, "batch", "b", "/b");
    assert_eq!(
        (ours.slot_held, ours.worktree_held, ours.count),
        (false, false, 0)
    );
    let theirs = dormant_reopen_usage(&dormant, "other", "b", "/b");
    assert_eq!(
        (theirs.slot_held, theirs.worktree_held, theirs.count),
        (true, true, 2)
    );
    assert!(reopen_admission(&[], &dormant, "batch", "b", "/b", 1).is_none());
    assert!(matches!(
        reopen_admission(&[], &dormant, "other", "b", "/b", 1),
        Some(SlotRefusal::AlreadyOpen)
    ));
    assert!(matches!(
        reopen_admission(&[], &dormant, "other", "c", "/b", 1),
        Some(SlotRefusal::WorktreeOwned)
    ));
    assert!(matches!(
        reopen_admission(&[], &dormant, "other", "c", "/c", 2),
        Some(SlotRefusal::CapacityReached)
    ));
    let live = [HeldSlot {
        id: "b",
        worktree: "/b",
    }];
    assert!(matches!(
        reopen_admission(&live, &dormant, "batch", "b", "/b", 3),
        Some(SlotRefusal::AlreadyOpen)
    ));
}

#[test]
fn identity_contract() {
    let retained = || ReopenPaths {
        home: "/home/a",
        worktree: "/work/a",
    };
    let foreign = || ReopenPaths {
        home: "/home/a",
        worktree: "/work/a/",
    };
    assert!(reopen_paths_match(retained(), retained()));
    assert!(!reopen_paths_match(retained(), foreign()));
    assert!(retained_reopen_matches::<()>(
        retained(),
        retained(),
        None,
        Some("thread"),
        "thread"
    ));
    assert!(!retained_reopen_matches(
        retained(),
        retained(),
        Some(()),
        Some("thread"),
        "thread"
    ));
    assert!(!retained_reopen_matches::<()>(
        retained(),
        retained(),
        None,
        Some("old"),
        "thread"
    ));
}

#[test]
fn writer_contract() {
    let expected = ReopenWriter {
        boot: "current",
        operation: "reopen",
    };
    let old = ReopenWriter {
        boot: "previous",
        operation: "reopen",
    };
    let other = ReopenWriter {
        boot: "current",
        operation: "different",
    };
    assert!(same_reopen_writer(expected, expected));
    assert!(!same_reopen_writer(expected, other));
    assert!(matches!(
        prepare_reopen_writer(Some(expected), expected, true),
        PrepareWriter::Reuse
    ));
    assert!(matches!(
        prepare_reopen_writer(Some(old), expected, true),
        PrepareWriter::Refuse
    ));
    assert!(matches!(
        prepare_reopen_writer(None, expected, false),
        PrepareWriter::Unclaimed
    ));
    assert!(matches!(
        prepare_reopen_writer(Some(old), expected, false),
        PrepareWriter::CheckPriorBoot("previous")
    ));
    assert!(matches!(
        publish_reopen_writer(None, expected, false, Some("thread"), "thread"),
        PublishWriter::Record
    ));
    assert!(matches!(
        publish_reopen_writer(Some(expected), expected, true, Some("thread"), "thread"),
        PublishWriter::Reuse
    ));
    assert!(matches!(
        publish_reopen_writer(None, expected, true, Some("thread"), "thread"),
        PublishWriter::Refuse
    ));
    assert!(matches!(
        publish_reopen_writer(Some(expected), expected, true, Some("old"), "thread"),
        PublishWriter::Refuse
    ));
    assert!(reopen_write_confirmed(false, false));
    assert!(reopen_write_confirmed(true, true));
    assert!(!reopen_write_confirmed(true, false));
}
