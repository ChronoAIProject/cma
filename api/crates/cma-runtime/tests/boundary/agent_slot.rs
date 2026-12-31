#[test]
fn agent_slot_admission_contract() {
    use cma_runtime::agent_slot_rules::{
        dormant_count, fits_agent_capacity, holds_agent_slot, holds_agent_worktree, same_slot,
        slot_admission, HeldSlot, SlotRefusal,
    };
    let live = [HeldSlot {
        id: "serving",
        worktree: "/work/current",
    }];
    let dormant = [HeldSlot {
        id: "paused",
        worktree: "/work/other",
    }];
    assert!(holds_agent_slot(&live, "serving", None));
    assert!(!holds_agent_slot(&live, "other", None));
    assert!(same_slot(Some("paused"), "paused"));
    assert!(!same_slot(Some("other"), "paused"));
    assert!(holds_agent_worktree(&dormant, "/work/other", None));
    assert!(!holds_agent_worktree(
        &dormant,
        "/work/other",
        Some("paused")
    ));
    assert_eq!(dormant_count(&dormant, None), 1);
    assert_eq!(dormant_count(&dormant, Some("paused")), 0);
    assert!(fits_agent_capacity(14, 1, 16));
    assert!(!fits_agent_capacity(15, 1, 16));
    assert!(matches!(
        slot_admission(&live, &dormant, "serving", "/work/current", None, 2),
        Some(SlotRefusal::AlreadyOpen)
    ));
    assert!(matches!(
        slot_admission(&live, &dormant, "new", "/work/current", None, 2),
        Some(SlotRefusal::CapacityReached)
    ));
    assert!(matches!(
        slot_admission(&live, &dormant, "new", "/work/current", None, 3),
        Some(SlotRefusal::WorktreeOwned)
    ));
    assert!(slot_admission(&live, &dormant, "paused", "/work/other", Some("paused"), 2).is_none());
}

#[test]
fn agent_slot_path_contract() {
    use cma_runtime::agent_slot_rules::{
        admit_durable_open, agent_contains_nul, slot_home, slot_worktree, valid_agent_command,
        DurableIdentity, PublishedPath,
    };
    use cma_runtime::filesystem_rules::PathPart;
    let root = &[PathPart::Root];
    assert!(matches!(
        slot_home(root, root, true),
        PublishedPath::CheckDirectory
    ));
    assert!(matches!(
        slot_home(&[PathPart::Current], root, false),
        PublishedPath::Refuse
    ));
    assert!(matches!(
        slot_worktree(Some(("work", "tree")), false),
        PublishedPath::Proceed
    ));
    assert!(matches!(
        slot_worktree::<()>(None, true),
        PublishedPath::Refuse
    ));
    assert!(agent_contains_nul(b"head\0tail"));
    assert!(!agent_contains_nul(b"headtail"));
    assert!(!valid_agent_command(b"process", &[b"\0"]));
    assert!(valid_agent_command(b"process", &[b""]));
    assert!(!valid_agent_command(b"", &[]));
    assert_eq!(
        admit_durable_open(DurableIdentity::Slot, true),
        Err((
            "agent_already_open",
            "agent slot has a durable open without a completed close"
        ))
    );
    assert_eq!(
        admit_durable_open(DurableIdentity::Worktree, true),
        Err((
            "worktree_agent_exists",
            "worktree already has a durable agent open"
        ))
    );
    assert_eq!(admit_durable_open(DurableIdentity::Worktree, false), Ok(()));
}

#[test]
fn agent_slot_recovery_contract() {
    use cma_runtime::agent_slot_rules::{
        prior_writer_preflight, requires_prior_writer_clear, retained_conversation_matches,
        retained_launch_matches, SlotResourceIdentity, WriterPreflight,
    };
    assert!(requires_prior_writer_clear(Some("older"), "current"));
    assert!(!requires_prior_writer_clear(Some("current"), "current"));
    assert!(!requires_prior_writer_clear(None, "current"));
    assert!(matches!(
        prior_writer_preflight(0, false),
        WriterPreflight::ReturnFaults
    ));
    assert!(matches!(
        prior_writer_preflight(2, false),
        WriterPreflight::RequireBoundary
    ));
    assert!(matches!(
        prior_writer_preflight(2, true),
        WriterPreflight::Publish
    ));
    let identity = || SlotResourceIdentity {
        id: "slot",
        home: "/home/slot",
        worktree: "/work/tree",
    };
    assert!(retained_launch_matches(identity(), identity()));
    let mut other = identity();
    other.home = "/home/other";
    assert!(!retained_launch_matches(identity(), other));
    assert!(retained_conversation_matches::<()>(
        None,
        Some("conversation"),
        "conversation"
    ));
    assert!(!retained_conversation_matches(
        Some(()),
        Some("conversation"),
        "conversation"
    ));
    assert!(!retained_conversation_matches::<()>(
        None,
        Some("other"),
        "conversation"
    ));
}
